//! Where to read the configuration from.

use std::path::PathBuf;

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
