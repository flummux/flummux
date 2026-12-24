//! Loading the configuration: reading the file and resolving it.

use std::path::{Path, PathBuf};

use flummux_config::{ConfigError, ConfigFile, ConfigSource, FileError};

use super::{ServerConfig, SettingsError};
use crate::command::CommandError;
use crate::format::Environment;

/// Where the server's configuration is looked for, and what of the
/// environment turning it into settings needs. It is filled once, so a
/// reload reads the same environment as the start did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConfigLoader {
    /// Where to look: the file `-f` named, else the default locations, or
    /// the file a `source-file` names; `None` when there is nowhere to look.
    pub source: Option<ConfigSource>,
    /// The home directory, which `~/` in a `source-file` path stands for and
    /// where a pane starts whose own directory cannot be used.
    pub home: Option<PathBuf>,
    /// `$SHELL`, which an empty `default-shell` means.
    pub shell: Option<String>,
    /// The variables the formats of the file may name.
    pub environment: Environment,
}

impl ConfigLoader {
    /// Reads the file `source` leads to and resolves it; the built-in
    /// configuration when there is nowhere to look or no file is found.
    ///
    /// Reading may block, so the server's reloads call this on a blocking
    /// thread.
    ///
    /// # Errors
    ///
    /// [`LoadError`], which displays as `{path}: {problem}`, ready to show the
    /// user.
    pub fn load(&self) -> Result<LoadedConfig, LoadError> {
        let shell = self.shell.as_deref();
        let found = match &self.source {
            Some(source) => flummux_config::load(source)
                .map_err(|FileError { path, error }| LoadError::Config { path, error })?,
            None => None,
        };
        let Some(ConfigFile { path, config }) = found else {
            return Ok(LoadedConfig {
                config: ServerConfig::defaults(shell),
                file: None,
            });
        };
        match ServerConfig::resolve_in(&config, shell, &self.environment) {
            Ok(config) => Ok(LoadedConfig {
                config,
                file: Some(path),
            }),
            Err(error) => Err(LoadError::Settings { path, error }),
        }
    }

    /// What a reload of `path` reads: the server's own source when `None`,
    /// else the file `path` names, a leading `~/` expanded, which must then
    /// be absolute.
    pub(crate) fn resolve(&self, path: Option<&Path>) -> Result<ConfigSource, CommandError> {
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
        Ok(ConfigSource::Explicit(expanded))
    }
}

/// A configuration ready to run, and the file it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedConfig {
    /// The resolved configuration.
    pub config: ServerConfig,
    /// The file that was read; `None` when none was found and `config` is
    /// the built-in one.
    pub file: Option<PathBuf>,
}

/// Why a configuration file could not be loaded. The text holds the whole
/// cause, so there is no `source()`.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    /// The file could not be read or parsed.
    #[error("{}: {error}", path.display())]
    Config {
        /// The file.
        path: PathBuf,
        /// What is wrong with it.
        error: ConfigError,
    },
    /// The file parsed but a setting in it cannot be used.
    #[error("{}: {error}", path.display())]
    Settings {
        /// The file.
        path: PathBuf,
        /// The setting at fault.
        error: SettingsError,
    },
    /// The task reading the file panicked or was cancelled.
    #[error("the configuration loader failed: {0}")]
    Task(tokio::task::JoinError),
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use super::*;

    fn load_from(source: ConfigSource) -> Result<LoadedConfig, LoadError> {
        let loader = ConfigLoader {
            source: Some(source),
            home: None,
            shell: Some("/bin/sh".to_owned()),
            ..ConfigLoader::default()
        };
        loader.load()
    }

    /// A file that holds `text`, in a directory that lasts as long as the
    /// first value.
    fn config_file(text: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, text).unwrap();
        (dir, path)
    }

    fn load_text(text: &str) -> (String, Result<LoadedConfig, LoadError>) {
        let (_dir, path) = config_file(text);
        let loaded = load_from(ConfigSource::Explicit(path.clone()));
        (path.display().to_string(), loaded)
    }

    #[test]
    fn load_reads_and_resolves() {
        let (path, loaded) = load_text("[options]\nbase-index = 1\npane-base-index = 2\n");
        let LoadedConfig { config, file } = loaded.unwrap();
        let windows = config.windows;
        assert_eq!((windows.base_index, windows.pane_base_index), (1, 2));
        assert_eq!(file, Some(path.into()));
    }

    #[test]
    fn load_errors_name_the_file_once() {
        let (path, syntax) = load_text("[options\n");
        let syntax = syntax.unwrap_err().to_string();
        assert!(syntax.starts_with(&format!("{path}: ")), "{syntax}");
        assert_eq!(syntax.matches(&path).count(), 1, "{syntax}");

        let (path, setting) = load_text("[options]\ndefault-terminal = \"\"\n");
        assert_eq!(
            setting.unwrap_err().to_string(),
            format!("{path}: [options] default-terminal: the terminal name cannot be empty")
        );

        let missing = ConfigSource::Explicit("/nonexistent/flummux.toml".into());
        let err = load_from(missing).unwrap_err().to_string();
        assert!(
            err.starts_with("/nonexistent/flummux.toml: cannot read: "),
            "{err}"
        );
    }

    #[tokio::test]
    async fn an_error_that_names_its_cause_has_no_source() {
        let (_, syntax) = load_text("[options\n");
        let (_, setting) = load_text("[options]\ndefault-terminal = \"\"\n");
        let task = tokio::spawn(std::future::pending::<()>());
        task.abort();
        let cancelled = LoadError::Task(task.await.unwrap_err());
        for err in [syntax.unwrap_err(), setting.unwrap_err(), cancelled] {
            assert!(err.source().is_none(), "{err:?}");
        }
    }

    #[test]
    fn no_config_file_is_the_defaults() {
        let source = ConfigSource::Search(vec!["/nonexistent/flummux.toml".into()]);
        let loaded = load_from(source).unwrap();
        assert_eq!(loaded.config, ServerConfig::defaults(Some("/bin/sh")));
        assert_eq!(loaded.file, None);
    }

    #[test]
    fn an_error_names_the_file_that_was_found() {
        let dir = tempfile::tempdir().unwrap();
        let [a, b] = ["a.toml", "b.toml"].map(|name| dir.path().join(name));
        std::fs::write(&b, "[options]\ndefault-terminal = \"\"\n").unwrap();
        let source = ConfigSource::Search(vec![a, b.clone()]);
        let err = load_from(source).unwrap_err();
        assert_eq!(
            err.to_string(),
            format!(
                "{}: [options] default-terminal: the terminal name cannot be empty",
                b.display()
            )
        );
    }

    #[test]
    fn with_nowhere_to_look_the_defaults_are_loaded() {
        let loader = ConfigLoader {
            shell: Some("/bin/zsh".to_owned()),
            ..ConfigLoader::default()
        };
        let LoadedConfig { config, file } = loader.load().unwrap();
        assert_eq!(config, ServerConfig::defaults(Some("/bin/zsh")));
        assert_eq!(file, None);
    }

    #[test]
    fn a_file_is_read_in_the_loaders_environment() {
        let (_dir, path) = config_file("[user-options]\nx = \"$NAME\"\n");
        let loader = ConfigLoader {
            source: Some(ConfigSource::Explicit(path)),
            environment: [("NAME", "a secret value")].into_iter().collect(),
            ..ConfigLoader::default()
        };
        let config = loader.load().unwrap().config;
        assert_eq!(config.user_options.text("x"), Some("a secret value"));
        assert!(!format!("{loader:?}").contains("a secret value"));
    }

    #[test]
    fn a_file_without_a_default_shell_gets_the_loaders() {
        let (_dir, path) = config_file("[options]\nbase-index = 1\n");
        let loader = ConfigLoader {
            source: Some(ConfigSource::Explicit(path.clone())),
            home: None,
            shell: Some("/bin/zsh".to_owned()),
            ..ConfigLoader::default()
        };
        let LoadedConfig { config, file } = loader.load().unwrap();
        assert_eq!(config.windows.base_index, 1);
        assert_eq!(config.panes.shell, "/bin/zsh");
        assert_eq!(file, Some(path));
    }
}
