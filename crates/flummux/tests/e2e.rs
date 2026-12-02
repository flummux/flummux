//! End-to-end tests: the built binary runs under a real PTY, auto-starts a
//! real server and drives real `/bin/sh` panes.
#![cfg(test)]

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitStatus;
use std::time::Duration;

use flummux_pty::{PtyCommand, PtyReader, PtySize, PtyWriter, spawn};
use rustix::process::{Pid, Signal, kill_process};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Child;
use tokio::time::timeout;

/// Only a guard against hangs: every wait below ends on a condition.
const GUARD: Duration = Duration::from_secs(20);
const SIZE: PtySize = PtySize { cols: 80, rows: 24 };
/// Types `C-b d`.
const DETACH: &[u8] = b"\x02d";
const READY_THEN_CAT: &str = "printf READY; exec cat";

/// A private runtime directory and home, shared by every process of a test.
/// Dropping it stops the test's server if the test did not already.
struct Harness {
    dir: TempDir,
    socket: String,
}

impl Harness {
    fn new(socket: &str) -> Harness {
        // Under /tmp with a short prefix: macOS's `$TMPDIR` would push the
        // socket path past the limit for Unix socket names.
        let dir = tempfile::Builder::new()
            .prefix("fxe")
            .tempdir_in("/tmp")
            .expect("create a temporary directory");
        Harness {
            dir,
            socket: socket.to_owned(),
        }
    }

    fn socket_path(&self) -> PathBuf {
        self.dir.path().join("flummux").join(&self.socket)
    }

    /// Runs `flummux -L <socket> <args>` on an 80x24 PTY with a controlled
    /// environment and `extra` variables.
    fn run(&self, args: &[&str], extra: &[(&str, &str)]) -> Terminal {
        let path = self.dir.path().as_os_str().to_owned();
        let mut env: Vec<(OsString, OsString)> = vec![
            ("PATH".into(), "/usr/bin:/bin".into()),
            ("HOME".into(), path.clone()),
            ("XDG_RUNTIME_DIR".into(), path),
            ("SHELL".into(), "/bin/sh".into()),
            ("TERM".into(), "xterm-256color".into()),
        ];
        env.extend(extra.iter().map(|(k, v)| ((*k).into(), (*v).into())));
        let mut command_line: Vec<OsString> = vec![
            env!("CARGO_BIN_EXE_flummux").into(),
            "-L".into(),
            (&self.socket).into(),
        ];
        command_line.extend(args.iter().map(OsString::from));
        let cmd = PtyCommand {
            argv: command_line,
            cwd: Some(self.dir.path().to_owned()),
            env,
            clear_env: true,
        };
        let (pty, child) = spawn(&cmd, SIZE).expect("start flummux");
        let (reader, writer) = pty.split();
        Terminal {
            reader,
            writer,
            child,
            seen: Vec::new(),
        }
    }

    /// Waits until the server has exited and removed its socket.
    async fn server_exits(&self) {
        let socket = self.socket_path();
        let gone = async {
            while socket.try_exists().expect("stat the socket") {
                tokio::task::yield_now().await;
            }
        };
        timeout(GUARD, gone).await.expect("the server exits");
    }

    /// Everything the server has logged so far.
    fn server_log(&self) -> String {
        let file = format!("{}.log", self.socket);
        std::fs::read_to_string(self.dir.path().join("flummux").join(file)).unwrap_or_default()
    }

    /// The pid the server logged when it started, if it did.
    fn server_pid(&self) -> Option<i32> {
        let log = self.server_log();
        let line = log.lines().rev().find(|l| l.contains("server starting"))?;
        line.split("pid=")
            .nth(1)?
            .split_whitespace()
            .next()?
            .parse()
            .ok()
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        // A test that failed halfway must not leave its server behind. The
        // socket's presence says the server is still ours to stop.
        if !self.socket_path().exists() {
            return;
        }
        if let Some(pid) = self.server_pid().and_then(Pid::from_raw) {
            let _ = kill_process(pid, Signal::TERM);
        }
    }
}

/// A `flummux` process on a PTY, and everything it has written so far.
struct Terminal {
    reader: PtyReader,
    writer: PtyWriter,
    child: Child,
    seen: Vec<u8>,
}

impl Terminal {
    /// Reads until the output so far contains `needle`.
    async fn read_until(&mut self, needle: &str) {
        let read = async {
            while !self.output().contains(needle) {
                let mut chunk = [0; 4096];
                let n = self.reader.read(&mut chunk).await.expect("read the pty");
                assert_ne!(n, 0, "EOF before {needle:?}: {:?}", self.output());
                self.seen.extend_from_slice(&chunk[..n]);
            }
        };
        timeout(GUARD, read)
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for {needle:?}: {:?}", self.output()));
    }

    fn output(&self) -> String {
        String::from_utf8_lossy(&self.seen).into_owned()
    }

    /// Sends EOF to the pane's `cat`, which ends its session, and checks the
    /// client says so and exits cleanly.
    async fn end_session(&mut self) {
        self.write(b"\x04").await;
        self.read_until("[exited]").await;
        assert!(self.finish().await.success());
    }

    async fn write(&mut self, bytes: &[u8]) {
        self.writer.write_all(bytes).await.expect("write the pty");
    }

    /// Reads to the end of the output, then reports how the process exited.
    async fn finish(&mut self) -> ExitStatus {
        let rest = async {
            let mut chunk = [0; 4096];
            // Linux reports a closed PTY as an error rather than as EOF.
            while let Ok(n) = self.reader.read(&mut chunk).await {
                if n == 0 {
                    break;
                }
                self.seen.extend_from_slice(&chunk[..n]);
            }
        };
        timeout(GUARD, rest).await.expect("output ends");
        let status = timeout(GUARD, self.child.wait()).await;
        status.expect("exits in time").expect("wait succeeds")
    }
}

#[tokio::test]
async fn new_detach_attach_round_trip() {
    let h = Harness::new("t");
    let mut first = h.run(
        &["new", "-s", "work", "--", "/bin/sh", "-c", READY_THEN_CAT],
        &[],
    );
    first.read_until("READY").await;
    first.write(b"abc\r").await;
    first.read_until("abc").await;
    first.write(DETACH).await;
    first.read_until("[detached (from session work)]").await;
    assert!(first.finish().await.success());

    let mut second = h.run(&["attach", "-t", "work"], &[]);
    second.read_until("READY").await;
    second.read_until("abc").await;
    second.end_session().await;
    h.server_exits().await;
}

#[tokio::test]
async fn attach_with_no_server_reports_no_sessions() {
    let h = Harness::new("t2");
    let mut term = h.run(&["attach"], &[]);
    term.read_until("no sessions").await;
    assert_eq!(term.finish().await.code(), Some(1));
    h.server_exits().await;
}

#[tokio::test]
async fn detached_new_session_then_attach() {
    let h = Harness::new("t3");
    let mut create = h.run(
        &[
            "new",
            "-d",
            "-s",
            "bg",
            "--",
            "/bin/sh",
            "-c",
            "printf BG; exec cat",
        ],
        &[],
    );
    assert!(create.finish().await.success());
    assert_eq!(create.output(), "", "a detached create prints nothing");

    let mut attached = h.run(&["attach", "-t", "bg"], &[]);
    attached.read_until("BG").await;
    attached.end_session().await;
    h.server_exits().await;
}

#[tokio::test]
async fn nested_attach_is_refused() {
    let h = Harness::new("t4");
    let mut term = h.run(&[], &[("FLUMMUX", "x")]);
    term.read_until("sessions should be nested with care, unset $FLUMMUX to force")
        .await;
    assert_eq!(term.finish().await.code(), Some(1));
    assert!(!h.socket_path().exists(), "no server was started");
}

#[tokio::test]
async fn server_does_not_stay_in_the_starting_directory() {
    let h = Harness::new("t5");
    // The client starts in the harness directory, so a server that kept it
    // would log that path.
    let mut create = h.run(
        &[
            "new",
            "-d",
            "-s",
            "bg",
            "--",
            "/bin/sh",
            "-c",
            READY_THEN_CAT,
        ],
        &[],
    );
    assert!(create.finish().await.success());
    let log = h.server_log();
    assert!(log.lines().any(|l| l.ends_with("cwd=/")), "{log}");

    let mut attached = h.run(&["attach", "-t", "bg"], &[]);
    // The pane's output means the client is attached and in raw mode. Input
    // typed earlier would be consumed by the terminal's own line discipline,
    // which Linux does not hide the way macOS's timing happens to.
    attached.read_until("READY").await;
    attached.end_session().await;
    h.server_exits().await;
}
