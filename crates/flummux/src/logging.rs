//! Logging to the server's log file.
//!
//! Never stderr: while a client is attached the terminal belongs to the
//! screen, and in `flummux mcp` stdout is the protocol wire.

use std::fs::OpenOptions;
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::Mutex;

use tracing_subscriber::EnvFilter;

/// Environment variable holding the log filter, in `RUST_LOG` syntax.
const LOG_VAR: &str = "FLUMMUX_LOG";

/// Sends this process's logs to `path`, filtered by `$FLUMMUX_LOG` or else by
/// `default_level` (`"info"`, `"warn"`, ...).
///
/// # Errors
///
/// Fails if the log file cannot be opened or a logger is already installed.
pub(crate) fn init_file_logging(path: &Path, default_level: &str) -> io::Result<()> {
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)?;
    let filter = EnvFilter::try_from_env(LOG_VAR).unwrap_or_else(|_| EnvFilter::new(default_level));
    tracing_subscriber::fmt()
        .with_writer(Mutex::new(file))
        .with_ansi(false)
        .with_env_filter(filter)
        .try_init()
        .map_err(io::Error::other)
}
