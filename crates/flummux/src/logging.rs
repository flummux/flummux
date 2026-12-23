//! Logging: to the server's log file, or to stderr for `flummux mcp`.
//!
//! Never stdout, and never stderr while a client is attached: the terminal
//! belongs to the screen, and in `flummux mcp` stdout is the protocol wire.
//! So a record that the log file refuses, as on a full disk, goes to stderr
//! only when it is the server's; a client's is lost.

mod fallback;

use std::backtrace::Backtrace;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::panic;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;

use tracing::{Level, Metadata};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

use fallback::Fallback;

/// Environment variable holding the log filter, in `RUST_LOG` syntax.
const LOG_VAR: &str = "FLUMMUX_LOG";

/// The target of a panic's record. A `$FLUMMUX_LOG` that names only the
/// server, set to find out why it crashes, must keep the record.
const PANIC_TARGET: &str = "flummux_server";

/// Sends the server's logs, its panics included, to `path`, and to stderr what
/// the file refuses. They are filtered by `$FLUMMUX_LOG` or else by
/// `default_level` (`"info"`, `"warn"`, ...).
///
/// # Errors
///
/// Fails if the log file cannot be opened, the thread that writes to stderr
/// cannot be started, or a logger is already installed.
pub(crate) fn init_server_logging(path: &Path, default_level: &str) -> io::Result<()> {
    let file = open_log(path)?;
    let fallback = Arc::new(Fallback::start(io::stderr())?);
    let log = ServerLog {
        file,
        fallback: Arc::clone(&fallback),
    };
    init_logging(Arc::new(log), default_level)?;
    log_panics(fallback);
    Ok(())
}

/// Sends a client's logs to `path`, the server's log file, filtered by
/// `$FLUMMUX_LOG` or else by `default_level`.
///
/// # Errors
///
/// Fails if the log file cannot be opened or a logger is already installed.
pub(crate) fn init_file_logging(path: &Path, default_level: &str) -> io::Result<()> {
    init_logging(Mutex::new(open_log(path)?), default_level)
}

/// Opens the log file at `path` to append to it, creating it if need be for
/// this user alone.
fn open_log(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
}

/// Sends this process's logs to stderr, filtered by `$FLUMMUX_LOG` or else by
/// `default_level`.
///
/// # Errors
///
/// Fails if a logger is already installed.
#[cfg(feature = "mcp")]
pub(crate) fn init_stderr_logging(default_level: &str) -> io::Result<()> {
    init_logging(io::stderr, default_level)
}

/// The server's log file, and where the records go that it refuses.
///
/// There must be no lock around a write: the panic hook of [`log_panics`]
/// logs too, and would wait for ever for one that the panicking thread holds.
/// The file is open for appending and a record is one write, which keeps the
/// records of several threads apart.
struct ServerLog {
    file: File,
    fallback: Arc<Fallback>,
}

impl Write for &ServerLog {
    fn write(&mut self, record: &[u8]) -> io::Result<usize> {
        if (&self.file).write_all(record).is_err() {
            self.fallback.write(record);
        }
        Ok(record.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Records every panic of this process from now on in its log, as an error
/// with the thread's name, the location, the message and a backtrace, which
/// does not need `$RUST_BACKTRACE`.
///
/// The panic hook installed before still runs, after the record is written,
/// unless `fallback` has been used. That hook writes to stderr with no limit
/// on how long it blocks, so a stderr that the fallback has filled would keep
/// a crashing server from exiting. The fallback then takes over from it for a
/// panic that `$FLUMMUX_LOG` keeps out of the log: it gets the message alone.
fn log_panics(fallback: Arc<Fallback>) {
    let previous = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        let thread = thread::current();
        let name = thread.name().unwrap_or("<unnamed>");
        let backtrace = Backtrace::force_capture();
        tracing::error!(
            target: PANIC_TARGET,
            "thread '{name}' {info}\nstack backtrace:\n{backtrace}"
        );
        if !fallback.used() {
            previous(info);
        } else if !tracing::event_enabled!(target: PANIC_TARGET, Level::ERROR, message) {
            fallback.write(format!("thread '{name}' {info}\n").as_bytes());
        }
    }));
}

/// Whether the record `metadata` describes may hold what an agent and a person
/// say to each other: the MCP library writes every call and its result into
/// its records below info.
fn quotes_calls(metadata: &Metadata<'_>) -> bool {
    let crate_name = metadata.target().split("::").next();
    crate_name == Some("rmcp") && *metadata.level() > Level::INFO
}

/// Sends this process's logs to `writer`, but for those that
/// [quote calls](quotes_calls), whatever the filter says. A failed write is not reported: the
/// subscriber would do so on stderr, over the screen of a client.
fn init_logging<W>(writer: W, default_level: &str) -> io::Result<()>
where
    W: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    let filter = EnvFilter::try_from_env(LOG_VAR).unwrap_or_else(|_| EnvFilter::new(default_level));
    tracing_subscriber::fmt()
        .with_writer(writer)
        .with_ansi(false)
        .with_env_filter(filter)
        .log_internal_errors(false)
        .finish()
        .with(filter_fn(|metadata| !quotes_calls(metadata)))
        .try_init()
        .map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use tempfile::NamedTempFile;

    use super::*;

    const PREVIOUS_HOOK: &str = "the hook installed before";

    /// Puts a hook that logs [`PREVIOUS_HOOK`] in front of the current one.
    fn install_a_hook_that_logs() {
        let default = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            tracing::error!("{PREVIOUS_HOOK}");
            default(info);
        }));
    }

    #[test]
    fn a_panic_off_the_main_thread_is_logged_before_the_previous_hook_runs() {
        install_a_hook_that_logs();
        let fallback = Fallback::start(io::sink()).expect("start the fallback");
        log_panics(Arc::new(fallback));
        let log = NamedTempFile::new().expect("create a log file");
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(Mutex::new(log.reopen().expect("open the log file")))
            .finish();
        let doomed = thread::Builder::new()
            .name("doomed".to_owned())
            .spawn(move || {
                tracing::subscriber::with_default(subscriber, || panic!("boom {}", 7));
            })
            .expect("start a thread");
        assert!(doomed.join().is_err(), "the panic still ends the thread");
        let logged = std::fs::read_to_string(log.path()).expect("read the log file");
        let first =
            "ERROR flummux_server: thread 'doomed' panicked at crates/flummux/src/logging.rs:";
        assert!(logged.contains(first), "{logged}");
        assert!(logged.contains(":\nboom 7\nstack backtrace:\n"), "{logged}");
        let (before, _) = logged
            .split_once(PREVIOUS_HOOK)
            .expect("the previous hook runs");
        assert!(before.contains(first), "{logged}");
    }
}
