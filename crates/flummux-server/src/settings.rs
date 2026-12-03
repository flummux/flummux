//! The configuration the server runs with, resolved from a `Config`.

use std::path::PathBuf;
use std::time::Duration;

use flummux_config::{Config, ConfigError, ConfigSource};

use crate::bindings::KeyTable;
use crate::policy::Policy;
use crate::render::Look;

/// The shell used when neither `default-shell` nor `$SHELL` names one.
const FALLBACK_SHELL: &str = "/bin/sh";

/// The highest `base-index`, as in tmux, which keeps window indices from
/// overflowing.
const MAX_BASE_INDEX: u32 = i32::MAX.unsigned_abs();
/// The highest `escape-time` in milliseconds, as in tmux.
const MAX_ESCAPE_TIME: u32 = 10_000;

/// The highest `history-limit`: a million lines of history per pane.
const MAX_HISTORY_LIMIT: u32 = 1_000_000;

/// Why a setting cannot be used, and where in the configuration it was set.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{at}: {message}")]
pub struct SettingsError {
    /// The setting, as the user would find it in the file.
    pub at: String,
    /// What is wrong with it.
    pub message: String,
}

impl SettingsError {
    /// An error at `[options] <option>`.
    pub(crate) fn option(option: &str, message: impl Into<String>) -> SettingsError {
        SettingsError {
            at: format!("[options] {option}"),
            message: message.into(),
        }
    }
}

/// How windows are numbered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WindowOptions {
    /// The index of a session's first window, and the lowest any window takes.
    pub(crate) base_index: u32,
    /// Whether closing a window renumbers the rest from `base_index`.
    pub(crate) renumber: bool,
}

/// What new panes run and the terminal they see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PaneDefaults {
    /// The program and arguments of a pane that names no command.
    pub(crate) command: Vec<String>,
    /// `TERM` in every pane.
    pub(crate) term: String,
    /// Lines of scrollback a new pane keeps.
    pub(crate) history: usize,
}

/// Everything the server takes from the configuration, resolved and checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerConfig {
    /// What the keys after the prefix do.
    pub(crate) keys: KeyTable,
    /// What agents may do.
    pub(crate) policy: Policy,
    /// How borders are drawn.
    pub(crate) look: Look,
    /// How windows are numbered.
    pub(crate) windows: WindowOptions,
    /// What new panes run.
    pub(crate) panes: PaneDefaults,
    /// How long a message stays on a client's screen; `None` keeps it
    /// until the client types a key.
    pub(crate) display_time: Option<Duration>,
}

impl ServerConfig {
    /// Resolves `config` without side effects. `shell_env` is `$SHELL`.
    ///
    /// # Errors
    ///
    /// [`SettingsError`] naming the first option or binding that is invalid.
    pub fn resolve(
        config: &Config,
        shell_env: Option<&str>,
    ) -> Result<ServerConfig, SettingsError> {
        let options = &config.options;
        if options.base_index > MAX_BASE_INDEX {
            return Err(SettingsError::option(
                "base-index",
                format!("cannot exceed {MAX_BASE_INDEX}"),
            ));
        }
        if options.escape_time > MAX_ESCAPE_TIME {
            return Err(SettingsError::option(
                "escape-time",
                format!("cannot exceed {MAX_ESCAPE_TIME}"),
            ));
        }
        if options.history_limit > MAX_HISTORY_LIMIT {
            return Err(SettingsError::option(
                "history-limit",
                format!("cannot exceed {MAX_HISTORY_LIMIT}"),
            ));
        }
        let specs = config.bindings().map_err(binding_error)?;
        Ok(ServerConfig {
            keys: KeyTable::from_specs(
                &options.prefix,
                &options.prefix2,
                options.repeat_time,
                options.escape_time,
                &specs,
            )?
            .with_mouse(options.mouse)
            .with_focus_events(options.focus_events),
            policy: Policy::from_config(&config.agents)?,
            look: Look::from_options(options)?,
            windows: WindowOptions {
                base_index: options.base_index,
                renumber: options.renumber_windows,
            },
            panes: pane_defaults(options, shell_env)?,
            display_time: (options.display_time > 0)
                .then(|| Duration::from_millis(u64::from(options.display_time))),
        })
    }

    /// The built-in configuration.
    ///
    /// # Panics
    ///
    /// Never: the built-in defaults are valid, which `defaults_resolve` pins.
    #[must_use]
    #[expect(
        clippy::expect_used,
        reason = "the built-in defaults are valid, which defaults_resolve pins"
    )]
    pub fn defaults(shell_env: Option<&str>) -> ServerConfig {
        ServerConfig::resolve(&Config::default(), shell_env)
            .expect("the built-in defaults are valid: pinned by defaults_resolve")
    }

    /// What the configuration grants, and which default keys the prefix took,
    /// that the user should be told about.
    #[must_use]
    pub fn warnings(&self) -> Vec<String> {
        let mut warnings = self.policy.warnings().to_vec();
        warnings.extend_from_slice(self.keys.warnings());
        warnings
    }
}

/// Why a configuration file could not be loaded.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    /// The file could not be read or parsed.
    #[error("{}: {source}", path.display())]
    Config {
        /// The file.
        path: PathBuf,
        /// What is wrong with it.
        source: ConfigError,
    },
    /// The file parsed but a setting in it cannot be used.
    #[error("{}: {source}", path.display())]
    Settings {
        /// The file.
        path: PathBuf,
        /// The setting at fault.
        source: SettingsError,
    },
    /// The task reading the file panicked or was cancelled.
    #[error("the configuration loader failed: {0}")]
    Task(#[from] tokio::task::JoinError),
}

/// Reads the file `source` names and resolves it, as the server does at start
/// and on `source-file`. `shell_env` is `$SHELL`.
///
/// # Errors
///
/// [`LoadError`], which displays as `{path}: {problem}`, ready to show the
/// user.
pub fn load_server_config(
    source: &ConfigSource,
    shell_env: Option<&str>,
) -> Result<ServerConfig, LoadError> {
    let config = flummux_config::load(source).map_err(|e| LoadError::Config {
        path: source.path.clone(),
        source: e,
    })?;
    ServerConfig::resolve(&config, shell_env).map_err(|e| LoadError::Settings {
        path: source.path.clone(),
        source: e,
    })
}

/// A binding table the schema cannot flatten, as a settings error.
fn binding_error(error: ConfigError) -> SettingsError {
    match error {
        ConfigError::Invalid { at, message } => SettingsError { at, message },
        other => SettingsError {
            at: "[bindings]".to_owned(),
            message: other.to_string(),
        },
    }
}

/// The command and `TERM` new panes get.
fn pane_defaults(
    options: &flummux_config::Options,
    shell_env: Option<&str>,
) -> Result<PaneDefaults, SettingsError> {
    if options.default_terminal.is_empty() {
        return Err(SettingsError::option(
            "default-terminal",
            "the terminal name cannot be empty",
        ));
    }
    let shell = [
        options.default_shell.as_str(),
        shell_env.unwrap_or_default(),
    ]
    .into_iter()
    .find(|shell| !shell.is_empty())
    .unwrap_or(FALLBACK_SHELL)
    .to_owned();
    let command = if options.default_command.is_empty() {
        vec![shell]
    } else {
        vec![shell, "-c".to_owned(), options.default_command.clone()]
    };
    Ok(PaneDefaults {
        command,
        term: options.default_terminal.clone(),
        history: usize::try_from(options.history_limit).unwrap_or(usize::MAX),
    })
}

#[cfg(test)]
mod tests;
