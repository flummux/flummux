//! Finding the config file the command line and environment point at.

use std::path::{Path, PathBuf};

use anyhow::Context;
use flummux_config::{ConfigSource, locate};

/// The file to read: `explicit` (made absolute against the current directory,
/// which the server does not share) or the default location.
pub(crate) fn locate_config(explicit: Option<&Path>) -> anyhow::Result<Option<ConfigSource>> {
    let explicit = explicit
        .map(std::path::absolute)
        .transpose()
        .context("cannot make the config file path absolute")?;
    Ok(locate(explicit.as_deref(), |key| std::env::var_os(key)))
}

/// The server's way of finding `$SHELL`, which resolution needs.
pub(crate) fn shell_env() -> Option<String> {
    std::env::var("SHELL").ok()
}

/// The path to hand to a server we start, if the user named one.
pub(crate) fn explicit_arg(source: Option<&ConfigSource>) -> Option<&PathBuf> {
    match source {
        Some(ConfigSource::Explicit(path)) => Some(path),
        Some(ConfigSource::Search(_)) | None => None,
    }
}
