//! Reloading the configuration: `source-file` queues a read, and the result
//! is applied whole once the event loop has it.

use std::path::{Path, PathBuf};

use flummux_config::ConfigSource;

use super::State;
use crate::command::{CommandError, Outcome};
use crate::model::ClientId;
use crate::settings::{LoadError, ServerConfig};

/// Who is waiting to hear how a reload went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Requester {
    /// An attached client that pressed a key bound to `source-file`: the
    /// result shows on its screen.
    Attached(ClientId),
    /// A command-line client, which is sent the result and exits with it.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the CLI's source-file waits for its result in a later task"
        )
    )]
    Cli(ClientId),
}

/// The reload in force: who asked for it and what it reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PendingReload {
    /// Who hears the result, if anyone.
    requester: Option<Requester>,
    /// The file being read.
    path: PathBuf,
}

/// What `source-file` tells a requester whose reload was replaced before
/// it finished.
const SUPERSEDED: &str = "superseded by a later source-file";

/// Work the state needs the event loop to do, because the state itself never
/// waits on the disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    /// Read and resolve this file on a blocking task, then report back with
    /// `StateMsg::ConfigLoaded` carrying the same `seq`.
    LoadConfig {
        /// Which request this is: only the latest one's result is used.
        seq: u64,
        /// The file to read.
        source: ConfigSource,
        /// Who is told how it went.
        requester: Option<Requester>,
    },
}

/// What the server knows about its own configuration file and environment.
#[derive(Debug, Clone, Default)]
pub(crate) struct ReloadEnv {
    /// The file the server started with, which `source-file` without a path
    /// reads again.
    pub(crate) source: Option<ConfigSource>,
    /// The home directory, for `~/` in paths.
    pub(crate) home: Option<PathBuf>,
    /// `$SHELL`, for resolving `default-shell`.
    pub(crate) shell: Option<String>,
}

impl ReloadEnv {
    /// The file `path` names: the server's own when `None`, else `path` with
    /// a leading `~/` expanded, which must then be absolute.
    fn resolve(&self, path: Option<&Path>) -> Result<ConfigSource, CommandError> {
        let Some(path) = path else {
            return self.source.clone().ok_or(CommandError::NoConfigFile);
        };
        let expanded = match (path.strip_prefix("~"), &self.home) {
            (Ok(rest), Some(home)) => home.join(rest),
            _ => path.to_path_buf(),
        };
        if !expanded.is_absolute() {
            return Err(CommandError::RelativeConfigPath(path.to_path_buf()));
        }
        Ok(ConfigSource {
            path: expanded,
            required: true,
        })
    }
}

impl State {
    /// Queues a read of the file `path` names. Nothing changes until the
    /// result arrives through [`State::config_loaded`].
    pub(super) fn source_file(
        &mut self,
        path: Option<&Path>,
        client: Option<ClientId>,
    ) -> Result<Outcome, CommandError> {
        let source = self.reload.resolve(path)?;
        let requester = client.map(Requester::Attached);
        self.reloads_issued += 1;
        let seq = self.reloads_issued;
        let pending = PendingReload {
            requester,
            path: source.path.clone(),
        };
        if let Some(older) = self.pending_reload.replace(pending) {
            self.report(older.requester, SUPERSEDED.to_owned());
        }
        self.effects.push(Effect::LoadConfig {
            seq,
            source,
            requester,
        });
        Ok(Outcome::ReloadQueued)
    }

    /// Tells `requester`, if there is one, how its reload went.
    fn report(&mut self, requester: Option<Requester>, text: String) {
        match requester {
            Some(Requester::Attached(client)) => {
                if let Err(err) = self.display_message(client, text) {
                    tracing::debug!(%client, "reload result not shown: {err}");
                }
            }
            Some(Requester::Cli(client)) => {
                tracing::debug!(%client, "reload result for the command line: {text}");
            }
            None => {}
        }
    }

    /// The work queued since the last call, for the event loop to carry out.
    pub(crate) fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    /// `$SHELL`, which loading a configuration needs.
    pub(crate) fn shell_env(&self) -> Option<String> {
        self.reload.shell.clone()
    }

    /// Handles the result of load `seq`. Only the latest request counts, so
    /// a slow older read cannot replace a newer one's configuration. A
    /// failed load is logged and changes nothing.
    pub(crate) fn config_loaded(&mut self, seq: u64, result: Result<ServerConfig, LoadError>) {
        if seq != self.reloads_issued {
            tracing::debug!(
                seq,
                latest = self.reloads_issued,
                "stale configuration dropped"
            );
            return;
        }
        let pending = self.pending_reload.take();
        let applied = result.map(|config| self.apply_config(config));
        if let Err(error) = &applied {
            tracing::warn!("configuration not reloaded: {error}");
        }
        let Some(PendingReload { requester, path }) = pending else {
            return;
        };
        let text = match applied {
            Ok(()) => format!("Reloaded {}", path.display()),
            Err(error) => error.to_string(),
        };
        self.report(requester, text);
    }

    /// Runs on `config` from now on. Windows and panes that exist keep their
    /// indices and owners; clients start over with the new keys and redraw.
    pub(crate) fn apply_config(&mut self, config: ServerConfig) {
        for warning in config.warnings() {
            tracing::warn!("{warning}");
        }
        self.config = config;
        let mut held = Vec::new();
        for (&id, client) in &mut self.clients {
            held.push((id, client.keys.reset()));
            client.needs_full = true;
        }
        held.sort_unstable_by_key(|(id, _)| *id);
        for (id, actions) in held {
            if let Err(err) = self.act_on(id, actions) {
                tracing::warn!(client = %id, "typed input lost on reload: {err}");
            }
        }
    }
}

#[cfg(test)]
mod tests;
