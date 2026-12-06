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
/// What [`Harness::run_held`]'s shell prints once `flummux` has exited.
const HELD: &str = "[held]";

/// What [`Harness::run_held_beside`]'s shell prints after `flummux`'s
/// process id.
const BESIDE: &str = "[beside]";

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

    /// The directory standing in for `$XDG_CONFIG_HOME`.
    fn config_home(&self) -> PathBuf {
        self.dir.path().join("xdg")
    }

    /// Writes `text` as the default config file.
    fn write_default_config(&self, text: &str) {
        let dir = self.config_home().join("flummux");
        std::fs::create_dir_all(&dir).expect("create the config directory");
        std::fs::write(dir.join("config.toml"), text).expect("write the config");
    }

    fn socket_path(&self) -> PathBuf {
        self.dir.path().join("flummux").join(&self.socket)
    }

    /// The environment every test process runs in: controlled, with `extra`
    /// variables added.
    fn env(&self, extra: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        let path = self.dir.path().as_os_str().to_owned();
        let mut env: Vec<(OsString, OsString)> = vec![
            ("PATH".into(), "/usr/bin:/bin".into()),
            ("HOME".into(), path.clone()),
            ("XDG_CONFIG_HOME".into(), self.config_home().into()),
            ("XDG_RUNTIME_DIR".into(), path),
            ("SHELL".into(), "/bin/sh".into()),
            ("TERM".into(), "xterm-256color".into()),
        ];
        env.extend(extra.iter().map(|(k, v)| ((*k).into(), (*v).into())));
        env
    }

    /// `flummux -L <socket> <args>`.
    fn command_line(&self, args: &[&str]) -> Vec<OsString> {
        let mut command_line: Vec<OsString> = vec![
            env!("CARGO_BIN_EXE_flummux").into(),
            "-L".into(),
            (&self.socket).into(),
        ];
        command_line.extend(args.iter().map(OsString::from));
        command_line
    }

    /// Runs `flummux -L <socket> <args>` on an 80x24 PTY with a controlled
    /// environment and `extra` variables.
    fn run(&self, args: &[&str], extra: &[(&str, &str)]) -> Terminal {
        self.run_on_terminal(self.command_line(args), extra)
    }

    /// Like [`Harness::run`], but a shell keeps the terminal open after
    /// `flummux` exits: it prints [`HELD`] and waits for a line, then exits
    /// with `flummux`'s status.
    ///
    /// For tests that check what a process wrote to its terminal just before
    /// exiting. A PTY drops what was written once its last writer closes
    /// before the master side is read, which happens under load.
    fn run_held(&self, args: &[&str]) -> Terminal {
        self.run_under_shell("\"$@\"; status=$?", args)
    }

    /// Like [`Harness::run_held`], but `flummux` runs beside the shell, not
    /// in its place in the foreground, and the shell first prints its
    /// process id, then [`BESIDE`]: [`Terminal::beside_pid`] reads it, so a
    /// test can signal `flummux` alone while the shell keeps the terminal
    /// open. The shell hands `flummux` the terminal as its input, which a
    /// shell otherwise takes away from a command it does not wait for.
    fn run_held_beside(&self, args: &[&str]) -> Terminal {
        let start = format!(
            "exec 3<&0; \"$@\" <&3 3<&- & printf '%s{BESIDE}' \"$!\"; wait \"$!\"; status=$?"
        );
        self.run_under_shell(&start, args)
    }

    /// Runs the shell script `start`, which runs `flummux` as its `"$@"`
    /// and leaves how it exited in `status`, then prints [`HELD`], waits for
    /// a line and exits with that status.
    fn run_under_shell(&self, start: &str, args: &[&str]) -> Terminal {
        let script = format!("{start}; printf '{HELD}'; read _; exit $status");
        let mut shell: Vec<OsString> =
            vec!["/bin/sh".into(), "-c".into(), script.into(), "sh".into()];
        shell.extend(self.command_line(args));
        self.run_on_terminal(shell, &[])
    }

    fn run_on_terminal(&self, argv: Vec<OsString>, extra: &[(&str, &str)]) -> Terminal {
        let cmd = PtyCommand {
            argv,
            cwd: Some(self.dir.path().to_owned()),
            env: self.env(extra),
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

    /// Runs `flummux -L <socket> <args>` to completion with no terminal and
    /// returns how it exited and what it wrote to stderr.
    ///
    /// For tests that only check a message. A PTY drops what the process
    /// wrote if it exits before the master side is read, which happens under
    /// load; a pipe keeps it until read.
    async fn run_to_end(&self, args: &[&str]) -> (ExitStatus, String) {
        self.run_to_end_with(args, &[]).await
    }

    /// Like [`Harness::run_to_end`], with `extra` environment variables.
    async fn run_to_end_with(&self, args: &[&str], extra: &[(&str, &str)]) -> (ExitStatus, String) {
        self.output_of(self.command_line(args), extra).await
    }

    /// Runs `flummux <args>` as a program in a pane would: no `-L`, the
    /// server found from `$FLUMMUX` and the pane from `$FLUMMUX_PANE`.
    async fn run_in_pane_env(&self, args: &[&str], pane: Option<&str>) -> (ExitStatus, String) {
        let server = format!("{},1", self.socket_path().display());
        let mut extra = vec![("FLUMMUX", server.as_str())];
        extra.extend(pane.map(|pane| ("FLUMMUX_PANE", pane)));
        let mut invocation: Vec<OsString> = vec![env!("CARGO_BIN_EXE_flummux").into()];
        invocation.extend(args.iter().map(OsString::from));
        self.output_of(invocation, &extra).await
    }

    /// A command for `invocation` in the harness's directory, with the
    /// controlled environment and `extra` variables, and nothing else.
    fn process(&self, invocation: &[OsString], extra: &[(&str, &str)]) -> tokio::process::Command {
        let mut command = tokio::process::Command::new(&invocation[0]);
        command
            .args(&invocation[1..])
            .current_dir(self.dir.path())
            .env_clear()
            .envs(self.env(extra));
        command
    }

    async fn output_of(
        &self,
        invocation: Vec<OsString>,
        extra: &[(&str, &str)],
    ) -> (ExitStatus, String) {
        let output = self
            .process(&invocation, extra)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .output();
        let output = timeout(GUARD, output)
            .await
            .expect("exits in time")
            .expect("start flummux");
        (
            output.status,
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    }

    /// A listener on the socket `flummux -L <socket>` connects to, standing
    /// in for a server.
    fn fake_server(&self) -> tokio::net::UnixListener {
        use std::os::unix::fs::DirBuilderExt;
        let dir = self.dir.path().join("flummux");
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .expect("create the socket directory");
        tokio::net::UnixListener::bind(self.socket_path()).expect("bind the fake server")
    }

    /// Runs `flummux -L <socket> mcp` with piped stdio and returns how it
    /// exited, what it wrote to stdout and what it wrote to stderr.
    ///
    /// Holds the child's stdin until it has exited: stdin at end of file is
    /// a clean exit.
    async fn run_mcp(&self) -> (ExitStatus, String, String) {
        let mut child = self
            .process(&self.command_line(&["mcp"]), &[])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("start flummux mcp");
        let stdin = child.stdin.take().expect("piped stdin");
        let output = timeout(GUARD, child.wait_with_output())
            .await
            .expect("exits in time")
            .expect("wait for flummux mcp");
        drop(stdin);
        (
            output.status,
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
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

    /// The process id of the `flummux` that [`Harness::run_held_beside`]
    /// started, which its shell prints first.
    async fn beside_pid(&mut self) -> Pid {
        self.read_until(BESIDE).await;
        let out = self.output();
        let digits = out.split(BESIDE).next().unwrap_or_default();
        let pid = digits.parse().ok().and_then(Pid::from_raw);
        pid.unwrap_or_else(|| panic!("no process id before {BESIDE:?}: {out:?}"))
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
async fn a_signalled_client_restores_the_terminal_and_keeps_the_session() {
    let h = Harness::new("s1");
    // The shell keeps the terminal open, so what the client writes as it
    // exits is still there to read.
    let mut term = h.run_held_beside(&["new", "-s", "work", "--", "/bin/sh", "-c", READY_THEN_CAT]);
    let client = term.beside_pid().await;
    term.read_until("READY").await;
    kill_process(client, Signal::TERM).expect("signal the client");
    term.read_until(HELD).await;
    let out = term.output();
    term.write(b"\n").await;
    assert_eq!(term.finish().await.code(), Some(1), "{out:?}");
    let left = out.rfind("\x1b[?1049l").expect("left the alternate screen");
    assert!(
        left > out.rfind("\x1b[?1049h").expect("entered it"),
        "{out:?}"
    );
    assert!(
        left < out.rfind("[terminated]").expect("exit line"),
        "{out:?}"
    );

    // Closing the PTY master is a real hang-up: the kernel sends SIGHUP.
    let Terminal {
        reader,
        writer,
        mut child,
        ..
    } = {
        let mut t = h.run(&["attach", "-t", "work"], &[]);
        t.read_until("READY").await;
        t
    };
    drop((reader, writer));
    let status = timeout(GUARD, child.wait())
        .await
        .expect("exits in time")
        .expect("wait");
    assert_eq!(status.code(), Some(1), "{status:?}");

    let mut again = h.run(&["attach", "-t", "work"], &[]);
    again.read_until("READY").await;
    again.end_session().await;
    h.server_exits().await;
}

/// Runs `flummux <args>` on a terminal and checks it prints `why`, exits
/// with status 1 and leaves no server behind.
async fn fails_on_a_terminal(h: &Harness, args: &[&str], why: &str) {
    let mut term = h.run_held(args);
    term.read_until(HELD).await;
    let out = term.output();
    assert!(out.contains(why), "{out:?}");
    term.write(b"\n").await;
    assert_eq!(term.finish().await.code(), Some(1), "{out:?}");
    h.server_exits().await;
}

#[tokio::test]
async fn attach_with_no_server_reports_no_sessions() {
    let h = Harness::new("t2");
    fails_on_a_terminal(&h, &["attach"], "no sessions").await;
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
async fn new_detached_whose_command_cannot_start_fails_with_why() {
    let h = Harness::new("e1");
    let (status, out) = h
        .run_to_end(&["new", "-d", "--", "/nonexistent/flummux-e2e"])
        .await;
    assert_eq!(status.code(), Some(1), "{out}");
    assert!(
        out.contains("%0 did not start: cannot start the pane's process"),
        "{out}"
    );
    h.server_exits().await;
}

#[tokio::test]
async fn new_whose_command_cannot_start_exits_with_why() {
    let h = Harness::new("e2");
    let args = ["new", "--", "/nonexistent/flummux-e2e"];
    let why = "[exited: %0 did not start: cannot start the pane's process";
    fails_on_a_terminal(&h, &args, why).await;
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

/// Runs `flummux <args>` as a program in pane `pane` would, and checks it
/// succeeded.
async fn run_in_pane(h: &Harness, pane: Option<&str>, args: &[&str]) {
    let (status, stderr) = h.run_in_pane_env(args, pane).await;
    assert!(status.success(), "{args:?} failed: {stderr}");
}

#[tokio::test]
async fn flummux_select_pane_from_inside_a_pane() {
    let h = Harness::new("t5");
    let script = r#"printf READY; read x; printf "GOT:%s" "$x"; exec cat"#;
    let mut create = h.run(
        &["new", "-d", "-s", "cli", "--", "/bin/sh", "-c", script],
        &[],
    );
    assert!(create.finish().await.success());
    let mut term = h.run(&["attach", "-t", "cli"], &[]);
    term.read_until("READY").await;

    run_in_pane(&h, Some("%0"), &["split-window", "-h"]).await;
    run_in_pane(&h, Some("%1"), &["select-pane", "-L"]).await;
    run_in_pane(&h, None, &["send-keys", "zz", "Enter"]).await;
    term.read_until("GOT:zz").await;
    term.write(DETACH).await;
    term.read_until("[detached").await;
    assert!(term.finish().await.success());
}

#[tokio::test]
async fn cli_without_server_errors() {
    let h = Harness::new("t6");
    let (status, stderr) = h.run_in_pane_env(&["select-pane", "-L"], Some("%0")).await;
    assert_eq!(status.code(), Some(1));
    let socket = h.socket_path();
    assert!(
        stderr.contains(&format!("no server running on {}", socket.display())),
        "{stderr}"
    );
    assert!(!socket.exists(), "no server was started");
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

const NEW_DETACHED: &[&str] = &["new", "-d", "--", "/bin/sh", "-c", READY_THEN_CAT];

#[tokio::test]
async fn bad_config_is_reported_before_start() {
    let h = Harness::new("c1");
    h.write_default_config("[options]\nprefx = 1\n");
    let (status, out) = h.run_to_end(NEW_DETACHED).await;
    assert_eq!(status.code(), Some(1), "{out}");
    assert!(out.contains("config.toml"), "{out}");
    assert!(out.contains("prefx"), "{out}");
    assert!(!h.socket_path().exists(), "no server was started");
}

#[tokio::test]
async fn explicit_missing_file_is_an_error() {
    let h = Harness::new("c2");
    let (status, out) = h
        .run_to_end(&["-f", "/nonexistent.toml", "new", "-d"])
        .await;
    assert_eq!(status.code(), Some(1), "{out}");
    assert!(out.contains("/nonexistent.toml"), "{out}");
    assert!(!h.socket_path().exists(), "no server was started");
}

#[tokio::test]
async fn relative_f_is_resolved_against_client_cwd() {
    let h = Harness::new("c3");
    std::fs::write(
        h.dir.path().join("cfg.toml"),
        "[options]\ndefault-command = \"printf ok; sleep 30\"\n",
    )
    .expect("write the config");
    let mut term = h.run(&["-f", "cfg.toml", "new"], &[]);
    term.read_until("ok").await;
    term.write(DETACH).await;
    assert!(term.finish().await.success());
}

#[tokio::test]
async fn missing_default_config_is_fine() {
    assert_silent_start(&Harness::new("c4")).await;
}

#[tokio::test]
async fn dangerous_allow_warns_but_starts() {
    let h = Harness::new("c5");
    h.write_default_config("[agents]\nallow = [\"pane.focus\"]\n");
    let (status, out) = h.run_to_end(NEW_DETACHED).await;
    assert!(status.success(), "{out}");
    assert!(
        out.contains("agents may run dangerous actions: pane.focus"),
        "{out}"
    );
    assert!(out.contains("warning = false"), "{out}");
    assert!(out.contains("flummux: warning: "), "{out}");
}

/// Starts a detached session and checks that the pre-start check prints
/// nothing.
async fn assert_silent_start(h: &Harness) {
    let (status, out) = h.run_to_end(NEW_DETACHED).await;
    assert!(status.success(), "{out}");
    assert_eq!(out, "");
}

/// Starts a server with `config` as the default config, silently.
async fn starts_silently(name: &str, config: &str) {
    let h = Harness::new(name);
    h.write_default_config(config);
    assert_silent_start(&h).await;
}

#[tokio::test]
async fn warning_false_silences_the_warning() {
    starts_silently(
        "c6",
        "[agents]\nallow = [\"pane.focus\"]\nwarning = false\n",
    )
    .await;
}

#[tokio::test]
async fn tmux_parity_fixture_loads_without_warnings() {
    starts_silently("c7", include_str!("fixtures/tmux-parity.toml")).await;
}

#[tokio::test]
async fn mcp_reports_a_version_mismatch_on_stderr_only() {
    use flummux_protocol::{
        ClientMessage, PROTOCOL_VERSION, ServerMessage, read_message, write_message,
    };

    let h = Harness::new("mcp-mismatch");
    let listener = h.fake_server();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.expect("accept the bridge");
        read_message::<_, ClientMessage>(&mut stream)
            .await
            .expect("read the hello");
        let reply = ServerMessage::VersionMismatch {
            server_version: PROTOCOL_VERSION + 1,
        };
        write_message(&mut stream, &reply)
            .await
            .expect("answer the hello");
        stream
    });
    let (status, stdout, stderr) = h.run_mcp().await;
    drop(
        timeout(GUARD, server)
            .await
            .expect("the fake server finishes in time")
            .expect("the fake server finishes"),
    );
    assert!(!status.success(), "{status:?}");
    assert_eq!(stdout, "");
    let theirs = format!("ours {PROTOCOL_VERSION}, theirs {}", PROTOCOL_VERSION + 1);
    assert!(stderr.contains(&theirs), "{stderr:?}");
}

#[tokio::test]
async fn mcp_ends_with_one_line_when_the_server_goes_away() {
    let h = Harness::new("mcp-gone");
    let listener = h.fake_server();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.expect("accept the bridge");
        flummux_protocol::server_handshake(&mut stream)
            .await
            .expect("greet the bridge");
    });
    let (status, stdout, stderr) = h.run_mcp().await;
    timeout(GUARD, server)
        .await
        .expect("the fake server finishes in time")
        .expect("the fake server finishes");
    assert!(!status.success(), "{status:?}");
    assert_eq!(stdout, "");
    assert_eq!(stderr.trim_end(), "flummux: the flummux server went away");
}

#[tokio::test]
async fn mcp_in_a_pane_of_a_server_that_is_not_running_reports_it_and_starts_none() {
    let h = Harness::new("mcp-own-gone");
    let (status, stderr) = h.run_in_pane_env(&["mcp"], Some("%1")).await;
    assert!(!status.success(), "{status:?}");
    let socket = h.socket_path();
    let expected = format!("no server running on {}", socket.display());
    assert!(stderr.contains(&expected), "{stderr:?}");
    assert!(
        !socket.try_exists().expect("stat the socket"),
        "a server was started"
    );
}
