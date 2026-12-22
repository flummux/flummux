//! Logging: to the server's log file, or to stderr for `flummux mcp`.
//!
//! Never stdout, and never stderr while a client is attached: the terminal
//! belongs to the screen, and in `flummux mcp` stdout is the protocol wire.

use std::backtrace::Backtrace;
use std::fs::OpenOptions;
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::panic;
use std::path::Path;
use std::sync::Mutex;
use std::thread;

use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::MakeWriter;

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
    init_logging(Mutex::new(file), default_level)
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

/// Records every panic of this process from now on in its log, as an error
/// with the thread's name, the location, the message and a backtrace, which
/// does not need `$RUST_BACKTRACE`. The panic hook installed before still
/// runs, after the record is written.
///
/// The event's target must stay `flummux_server`: a `$FLUMMUX_LOG` that names
/// only the server, set to find out why it crashes, must keep the record.
pub(crate) fn log_panics() {
    let previous = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        let thread = thread::current();
        let name = thread.name().unwrap_or("<unnamed>");
        let backtrace = Backtrace::force_capture();
        tracing::error!(
            target: "flummux_server",
            "thread '{name}' {info}\nstack backtrace:\n{backtrace}"
        );
        previous(info);
    }));
}

/// Sends this process's logs to `writer`. A log that cannot be written stays
/// silent: the subscriber would report it on stderr while it holds the
/// writer's lock, and a panic there, with stderr gone too, would leave the
/// hook of [`log_panics`] waiting for that lock for ever.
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
        log_panics();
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
