//! Reloading the configuration: `source-file` queues a read, and the result
//! is applied whole once the event loop has it.

use std::path::{Path, PathBuf};

use flummux_config::ConfigSource;
use flummux_protocol::ServerMessage;

use super::State;
use crate::command::{CommandError, Outcome, Requester};
use crate::model::ClientId;
use crate::settings::{LoadError, ServerConfig};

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
        requester: Option<Requester>,
    ) -> Result<Outcome, CommandError> {
        let source = self.reload.resolve(path)?;
        self.reloads_issued += 1;
        let seq = self.reloads_issued;
        let pending = PendingReload {
            requester,
            path: source.path.clone(),
        };
        if let Some(older) = self.pending_reload.replace(pending) {
            self.report(older.requester, Err(SUPERSEDED.to_owned()));
        }
        self.effects.push(Effect::LoadConfig { seq, source });
        Ok(Outcome::ReloadQueued)
    }

    /// Tells `requester`, if there is one, how its reload went: `Ok` with
    /// what to show on success, `Err` with why it failed. Every requester is
    /// told exactly once.
    fn report(&mut self, requester: Option<Requester>, result: Result<String, String>) {
        match requester {
            Some(Requester::Attached(client)) => {
                let (Ok(text) | Err(text)) = result;
                if let Err(err) = self.display_message(client, text) {
                    tracing::debug!(%client, "reload result not shown: {err}");
                }
            }
            Some(Requester::Cli(client)) => {
                let error = result.err();
                self.send_to(client, ServerMessage::CommandResult { error });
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
        let result = match applied {
            Ok(()) => Ok(format!("Reloaded {}", path.display())),
            Err(error) => Err(error.to_string()),
        };
        self.report(requester, result);
    }

    /// Runs on `config` from now on. Windows and panes that exist keep their
    /// indices and owners; clients start over with the new keys and redraw.
    pub(crate) fn apply_config(&mut self, config: ServerConfig) {
        for warning in config.warnings() {
            tracing::warn!("{warning}");
        }
        self.config = config;
        let mouse_on = self.config.keys.mouse();
        let mut held = Vec::new();
        for (&id, client) in &mut self.clients {
            held.push((id, client.keys.reset()));
            client.needs_full = true;
            if !mouse_on {
                client.grab = None;
            }
        }
        let attached: Vec<ClientId> = self
            .clients
            .iter()
            .filter(|(_, client)| client.attached.is_some())
            .map(|(&id, _)| id)
            .collect();
        for id in attached {
            self.send_host_modes(id);
        }
        held.sort_unstable_by_key(|(id, _)| *id);
        for (id, actions) in held {
            self.clear_message_on_keys(id, &actions);
            if let Err(err) = self.act_on(id, actions) {
                tracing::warn!(client = %id, "typed input lost on reload: {err}");
            }
        }
    }
}

#[cfg(test)]
mod tests;
