//! Finding the configuration file.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// A configuration file to read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigSource {
    /// Where the file is.
    pub path: PathBuf,
    /// Whether a missing file is an error (true when named explicitly).
    pub required: bool,
}

/// Finds the configuration file: `explicit` if given, else
/// `$XDG_CONFIG_HOME/flummux/config.toml` (when absolute), else
/// `$HOME/.config/flummux/config.toml`. `None` when neither variable helps.
pub fn locate(
    explicit: Option<&Path>,
    env: impl Fn(&str) -> Option<OsString>,
) -> Option<ConfigSource> {
    if let Some(path) = explicit {
        return Some(ConfigSource {
            path: path.to_path_buf(),
            required: true,
        });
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
    Some(ConfigSource {
        path: base.join("flummux").join("config.toml"),
        required: false,
    })
}
