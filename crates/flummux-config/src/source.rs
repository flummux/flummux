//! Where to read the configuration from.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Which file the configuration is read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigSource {
    /// This file, which must exist.
    Explicit(PathBuf),
    /// These files, tried in order. The first that exists is the whole
    /// configuration; when none exists, the defaults are used.
    Search(Vec<PathBuf>),
}

impl ConfigSource {
    /// Every file that may be read, in the order they are tried.
    pub fn paths(&self) -> &[PathBuf] {
        match self {
            Self::Explicit(path) => std::slice::from_ref(path),
            Self::Search(paths) => paths,
        }
    }
}

/// Finds the configuration file: `explicit` if given, else
/// `$XDG_CONFIG_HOME/flummux/config.toml` (when absolute), else
/// `$HOME/.config/flummux/config.toml`. `None` when neither variable helps.
pub fn locate(
    explicit: Option<&Path>,
    env: impl Fn(&str) -> Option<OsString>,
) -> Option<ConfigSource> {
    if let Some(path) = explicit {
        return Some(ConfigSource::Explicit(path.to_path_buf()));
    }
    let base = env("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            env("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|home| home.join(".config"))
        })?;
    let path = base.join("flummux").join("config.toml");
    Some(ConfigSource::Search(vec![path]))
}
