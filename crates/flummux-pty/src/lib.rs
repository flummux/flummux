//! Pseudoterminals for flummux panes.
//!
//! [`spawn()`] allocates a PTY, starts a child on its slave side as a session
//! leader with the PTY as its controlling terminal, and returns the master as
//! an async reader and writer.
//!
//! This is the one workspace crate that does not forbid `unsafe_code`: making
//! the child a session leader needs a `pre_exec` hook, and that hook lives in
//! the `spawn` module alone. Everything else here uses safe `rustix` calls.

mod io;
mod open;
mod spawn;

use std::ffi::OsString;
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::sync::Arc;

use rustix::io::Errno;
use rustix::termios::Winsize;
use tokio::io::unix::AsyncFd;
use tokio::process::Child;

pub use io::{PtyReader, PtyWriter};

/// A terminal size in character cells.
///
/// Zero is clamped to one when the size is applied, since a zero-sized
/// terminal confuses many programs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PtySize {
    /// Width in columns.
    pub cols: u16,
    /// Height in rows.
    pub rows: u16,
}

impl PtySize {
    fn to_winsize(self) -> Winsize {
        Winsize {
            ws_row: self.rows.max(1),
            ws_col: self.cols.max(1),
            ws_xpixel: 0,
            ws_ypixel: 0,
        }
    }
}

/// What to run inside a PTY.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PtyCommand {
    /// The program followed by its arguments. Must not be empty.
    pub argv: Vec<OsString>,
    /// The child's working directory, or the caller's when `None`.
    pub cwd: Option<PathBuf>,
    /// Environment variables to set, applied after `clear_env`.
    pub env: Vec<(OsString, OsString)>,
    /// Start from an empty environment instead of inheriting the caller's.
    pub clear_env: bool,
}

/// Failures to start or resize a PTY.
#[derive(Debug, thiserror::Error)]
pub enum PtyError {
    /// The command's `argv` was empty.
    #[error("the command to run is empty")]
    EmptyCommand,
    /// Allocating or configuring the PTY failed.
    #[error("cannot open a pseudoterminal")]
    Open(#[source] Errno),
    /// Starting the child failed.
    #[error("cannot start the command")]
    Spawn(#[source] std::io::Error),
    /// Setting the terminal size failed.
    #[error("cannot resize the pseudoterminal")]
    Resize(#[source] Errno),
}

/// The master side of a PTY whose child is running.
#[derive(Debug)]
pub struct Pty {
    master: AsyncFd<OwnedFd>,
}

impl Pty {
    /// Splits the master into a reader and a writer. Dropping both closes the
    /// master, which hangs up the child.
    pub fn split(self) -> (PtyReader, PtyWriter) {
        io::split(Arc::new(self.master))
    }
}

/// Runs `cmd` on a new PTY of the given size.
///
/// The child is a session leader whose controlling terminal is the PTY, with
/// the slave as its stdin, stdout and stderr and no other descriptors.
///
/// # Errors
///
/// [`PtyError::EmptyCommand`] if `argv` is empty, [`PtyError::Open`] if the
/// PTY cannot be set up and [`PtyError::Spawn`] if the child cannot start.
///
/// # Panics
///
/// If called outside a tokio runtime.
pub fn spawn(cmd: &PtyCommand, size: PtySize) -> Result<(Pty, Child), PtyError> {
    // Checked before anything else so that a bad command allocates nothing.
    let program = cmd.argv.first().ok_or(PtyError::EmptyCommand)?;
    let pair = open::open(size).map_err(PtyError::Open)?;
    // Registering the master before spawning means a failure here cannot
    // leave a child running with nobody holding its terminal.
    let master = register(pair.master)
        .map_err(|err| PtyError::Open(Errno::from_io_error(&err).unwrap_or(Errno::IO)))?;
    let child = spawn::spawn_on(pair.slave, program, cmd)?;
    Ok((Pty { master }, child))
}

/// Registers the master with the tokio reactor.
#[expect(
    deprecated,
    reason = "tokio deprecated the checked constructor because an arbitrary AsRawFd type may close or swap its descriptor while registered; an OwnedFd cannot, so it meets register's I/O-safety contract, and this keeps the crate to its one approved pre_exec block"
)]
fn register(master: OwnedFd) -> std::io::Result<AsyncFd<OwnedFd>> {
    AsyncFd::new(master)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::process::ExitStatus;
    use std::time::Duration;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::time::timeout;

    use super::*;

    const SIZE: PtySize = PtySize { cols: 80, rows: 24 };
    /// Only a guard against hangs: every wait below ends on a condition.
    const GUARD: Duration = Duration::from_secs(10);

    /// A command with a fixed environment, independent of the host's.
    fn command(argv: &[&str]) -> PtyCommand {
        PtyCommand {
            argv: argv.iter().map(OsString::from).collect(),
            cwd: None,
            env: vec![("PATH".into(), "/usr/bin:/bin".into())],
            clear_env: true,
        }
    }

    fn start(argv: &[&str]) -> (PtyReader, PtyWriter, Child) {
        let (pty, child) = spawn(&command(argv), SIZE).expect("spawn succeeds");
        let (reader, writer) = pty.split();
        (reader, writer, child)
    }

    fn start_sh(script: &str) -> (PtyReader, PtyWriter, Child) {
        start(&["/bin/sh", "-c", script])
    }

    /// Reads until `needle` has appeared `count` times, returning all output.
    async fn read_until(reader: &mut PtyReader, needle: &str, count: usize) -> String {
        let mut seen = Vec::new();
        let read = async {
            while String::from_utf8_lossy(&seen).matches(needle).count() < count {
                let mut chunk = [0; 1024];
                let n = reader.read(&mut chunk).await.expect("read succeeds");
                assert_ne!(n, 0, "EOF before {needle:?}: {seen:?}");
                seen.extend_from_slice(&chunk[..n]);
            }
        };
        timeout(GUARD, read).await.expect("output arrives in time");
        String::from_utf8_lossy(&seen).into_owned()
    }

    async fn read_all(reader: &mut PtyReader) -> String {
        let mut out = Vec::new();
        timeout(GUARD, reader.read_to_end(&mut out))
            .await
            .expect("EOF arrives in time")
            .expect("read to EOF succeeds");
        String::from_utf8_lossy(&out).into_owned()
    }

    async fn wait(child: &mut Child) -> ExitStatus {
        timeout(GUARD, child.wait())
            .await
            .expect("child exits in time")
            .expect("wait succeeds")
    }

    /// Runs a command to completion, returning its output once it has exited.
    async fn run(argv: &[&str]) -> String {
        let (mut reader, _writer, mut child) = start(argv);
        let out = read_all(&mut reader).await;
        assert!(wait(&mut child).await.success(), "{argv:?} failed: {out}");
        out
    }

    async fn run_sh(script: &str) -> String {
        run(&["/bin/sh", "-c", script]).await
    }

    #[tokio::test]
    async fn child_output_is_readable() {
        assert!(run_sh("printf hi").await.contains("hi"));
    }

    #[tokio::test]
    async fn eof_after_child_exits_is_clean() {
        let (mut reader, _writer, mut child) = start_sh("printf bye");
        assert!(read_all(&mut reader).await.contains("bye"));
        // Reading again after EOF stays at EOF instead of surfacing `EIO`.
        let mut rest = [0; 16];
        assert_eq!(reader.read(&mut rest).await.expect("read after EOF"), 0);
        assert!(wait(&mut child).await.success());
    }

    #[tokio::test]
    async fn writes_reach_the_child() {
        let (mut reader, mut writer, mut child) = start(&["/bin/cat"]);
        writer.write_all(b"ping\n").await.expect("write succeeds");
        // Once from the terminal's echo and once from cat itself.
        read_until(&mut reader, "ping", 2).await;
        drop((reader, writer));
        wait(&mut child).await;
    }

    #[tokio::test]
    async fn initial_size_and_resize_apply() {
        let (mut reader, mut writer, mut child) = start_sh("stty size; read _; stty size");
        read_until(&mut reader, "24 80", 1).await;
        writer
            .resize(PtySize {
                cols: 100,
                rows: 30,
            })
            .expect("resize succeeds");
        writer.write_all(b"\n").await.expect("write succeeds");
        assert!(read_all(&mut reader).await.contains("30 100"));
        assert!(wait(&mut child).await.success());
    }

    #[tokio::test]
    async fn child_has_controlling_terminal() {
        let out = run_sh("tty && test -t 0 && printf CTTY:$(ps -o tty= -p $$)").await;
        assert!(out.contains("/dev/"), "{out}");
        let (_, tty) = out.split_once("CTTY:").expect("ps ran");
        let tty = tty.trim();
        // `ps` shows `?` (Linux) or `??` (macOS) for no controlling terminal.
        assert!(!tty.is_empty() && !tty.starts_with('?'), "{out}");
    }

    /// Linux `ps` reports the session id directly.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn child_is_session_leader() {
        let out = run_sh("ps -o sid= -p $$; echo $$").await;
        let ids: Vec<&str> = out.split_whitespace().collect();
        assert!(ids.len() == 2 && ids[0] == ids[1], "{out}");
    }

    /// macOS `ps` has no session id column, but flags session leaders with `s`.
    #[cfg(not(target_os = "linux"))]
    #[tokio::test]
    async fn child_is_session_leader() {
        let out = run_sh("ps -o stat= -p $$").await;
        assert!(out.contains('s'), "{out}");
    }

    #[tokio::test]
    async fn sigpipe_is_default_in_child() {
        let out = run_sh("yes | head -n1; printf END").await;
        assert!(out.contains('y') && out.contains("END"), "{out}");
        assert!(!out.contains("Broken pipe"), "{out}");
    }

    #[cfg(target_os = "linux")]
    const FD_DIR: &str = "/proc/self/fd";
    #[cfg(not(target_os = "linux"))]
    const FD_DIR: &str = "/dev/fd";

    fn fd_set(listing: &str) -> BTreeSet<u32> {
        listing
            .split_whitespace()
            .map(|fd| fd.parse().expect("fd listing holds numbers"))
            .collect()
    }

    #[tokio::test]
    async fn no_fds_leak_into_child() {
        // A plain child shows what any child inherits from the test harness
        // (normally only 0, 1 and 2), so the PTY child must match it exactly.
        let baseline = std::process::Command::new("/bin/ls")
            .arg(FD_DIR)
            .env_clear()
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .expect("ls runs");
        let baseline = fd_set(&String::from_utf8_lossy(&baseline.stdout));
        let in_pty = fd_set(&run(&["/bin/ls", FD_DIR]).await);
        assert!(in_pty.is_superset(&BTreeSet::from([0, 1, 2])), "{in_pty:?}");
        assert_eq!(in_pty, baseline);
    }

    #[tokio::test]
    async fn dropping_master_hangs_up_child() {
        let (mut reader, writer, mut child) =
            start_sh("trap 'exit 7' HUP; printf R; while :; do read _; done");
        read_until(&mut reader, "R", 1).await;
        drop((reader, writer));
        assert_eq!(wait(&mut child).await.code(), Some(7));
    }

    #[test]
    fn empty_argv_is_rejected() {
        let result = spawn(&PtyCommand::default(), SIZE);
        assert!(matches!(result, Err(PtyError::EmptyCommand)));
    }
}
