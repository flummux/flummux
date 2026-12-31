//! What every end-to-end test runs on: a private directory for the test's
//! server, the `flummux` processes it starts, and the hang guard.

use std::ffi::OsString;
use std::io::{PipeReader, Write};
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Output, Stdio};
use std::time::Duration;

use flummux_protocol::{Cell, Size, ensure_private_dir};
use flummux_pty::{PtyCommand, PtyReader, PtySize, PtyWriter, spawn};
use flummux_server::LonePane;
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::process::{Pid, Signal, getuid, kill_process};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Child;
use tokio::time::timeout;

#[cfg(feature = "mcp")]
mod bridge;
#[cfg(feature = "mcp")]
pub(crate) use bridge::Bridge;

/// Only a guard against hangs: every wait below ends on a condition.
pub(crate) const GUARD: Duration = Duration::from_secs(20);
const SIZE: PtySize = PtySize { cols: 80, rows: 24 };
/// Types `C-b d`.
pub(crate) const DETACH: &[u8] = b"\x02d";
pub(crate) const READY_THEN_CAT: &str = "printf READY; exec cat";
/// Starts a detached session whose one pane prints `READY`.
pub(crate) const NEW_DETACHED: &[&str] = &["new", "-d", "--", "/bin/sh", "-c", READY_THEN_CAT];
/// What [`Harness::run_held`]'s shell prints once `flummux` has exited.
pub(crate) const HELD: &str = "[held]";

/// What [`Harness::run_held_beside`]'s shell prints after `flummux`'s
/// process id.
const BESIDE: &str = "[beside]";

/// A private runtime directory and home, shared by every process of a test.
/// Dropping it stops the test's server if the test did not already.
pub(crate) struct Harness {
    pub(crate) dir: TempDir,
    socket: String,
}

impl Harness {
    pub(crate) fn new(socket: &str) -> Harness {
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

    /// The default config file.
    pub(crate) fn default_config_path(&self) -> PathBuf {
        self.config_home().join("flummux").join("config.toml")
    }

    /// Writes `text` as the default config file.
    pub(crate) fn write_default_config(&self, text: &str) {
        let file = self.default_config_path();
        let dir = file.parent().expect("a file in a directory");
        std::fs::create_dir_all(dir).expect("create the config directory");
        std::fs::write(file, text).expect("write the config");
    }

    pub(crate) fn socket_path(&self) -> PathBuf {
        self.dir.path().join("flummux").join(&self.socket)
    }

    /// A listener on the socket `flummux -L <socket>` connects to, standing
    /// in for a server.
    pub(crate) fn fake_server(&self) -> tokio::net::UnixListener {
        use std::os::unix::fs::DirBuilderExt;
        let dir = self.dir.path().join("flummux");
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .expect("create the socket directory");
        tokio::net::UnixListener::bind(self.socket_path()).expect("bind the fake server")
    }

    /// The file a server locks while it has its name, in a directory that
    /// this makes sure exists.
    pub(crate) fn lock_path(&self) -> PathBuf {
        let socket = self.socket_path();
        let dir = socket.parent().expect("the socket is in a directory");
        ensure_private_dir(dir, getuid().as_raw()).expect("create the socket directory");
        dir.join(format!("{}.lock", self.socket))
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
    pub(crate) fn run(&self, args: &[&str], extra: &[(&str, &str)]) -> Terminal {
        self.run_on_terminal(self.command_line(args), extra)
    }

    /// Like [`Harness::run`], but a shell keeps the terminal open after
    /// `flummux` exits: it prints [`HELD`] and waits for a line, then exits
    /// with `flummux`'s status.
    ///
    /// For tests that check what a process wrote to its terminal just before
    /// exiting. A PTY drops what was written once its last writer closes
    /// before the master side is read, which happens under load.
    pub(crate) fn run_held(&self, args: &[&str]) -> Terminal {
        self.run_held_with(args, &[])
    }

    /// Like [`Harness::run_held`], with `extra` variables added to the
    /// environment.
    pub(crate) fn run_held_with(&self, args: &[&str], extra: &[(&str, &str)]) -> Terminal {
        self.run_under_shell("\"$@\"; status=$?", args, extra)
    }

    /// Like [`Harness::run_held`], with the shell redirection `redirect`, such
    /// as `<typed`, applied to `flummux` alone. Files are relative to the
    /// harness's directory.
    pub(crate) fn run_held_redirected(&self, redirect: &str, args: &[&str]) -> Terminal {
        self.run_under_shell(&format!("\"$@\" {redirect}; status=$?"), args, &[])
    }

    /// Like [`Harness::run_held`], on a terminal whose erase character is
    /// `erase`, written as `stty` takes it.
    pub(crate) fn run_held_erasing(&self, erase: &str, args: &[&str]) -> Terminal {
        let start = format!("stty erase '{erase}'; \"$@\"; status=$?");
        self.run_under_shell(&start, args, &[])
    }

    /// Like [`Harness::run_held`], but `flummux` runs beside the shell, not
    /// in its place in the foreground, and the shell first prints its
    /// process id, then [`BESIDE`]: [`Terminal::beside_pid`] reads it, so a
    /// test can signal `flummux` alone while the shell keeps the terminal
    /// open. The shell hands `flummux` the terminal as its input, which a
    /// shell otherwise takes away from a command it does not wait for.
    pub(crate) fn run_held_beside(&self, args: &[&str]) -> Terminal {
        let start = format!(
            "exec 3<&0; \"$@\" <&3 3<&- & printf '%s{BESIDE}' \"$!\"; wait \"$!\"; status=$?"
        );
        self.run_under_shell(&start, args, &[])
    }

    /// Runs the shell script `start`, which runs `flummux` as its `"$@"`
    /// and leaves how it exited in `status`, then prints [`HELD`], waits for
    /// a line and exits with that status. `extra` variables are added to the
    /// environment.
    fn run_under_shell(&self, start: &str, args: &[&str], extra: &[(&str, &str)]) -> Terminal {
        let script = format!("{start}; printf '{HELD}'; read _; exit $status");
        self.run_on_terminal(self.under_shell(&script, args), extra)
    }

    /// A shell running `script`, with `flummux -L <socket> <args>` as its
    /// `"$@"`.
    fn under_shell(&self, script: &str, args: &[&str]) -> Vec<OsString> {
        let mut shell: Vec<OsString> =
            vec!["/bin/sh".into(), "-c".into(), script.into(), "sh".into()];
        shell.extend(self.command_line(args));
        shell
    }

    fn run_on_terminal(&self, argv: Vec<OsString>, extra: &[(&str, &str)]) -> Terminal {
        let cmd = PtyCommand {
            argv,
            arg0: None,
            cwd: Some(self.dir.path().to_owned()),
            env: self.env(extra),
            unset: Vec::new(),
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
    pub(crate) async fn run_to_end(&self, args: &[&str]) -> (ExitStatus, String) {
        self.run_to_end_with(args, &[]).await
    }

    /// Like [`Harness::run_to_end`], with `extra` variables added to the
    /// environment.
    pub(crate) async fn run_to_end_with(
        &self,
        args: &[&str],
        extra: &[(&str, &str)],
    ) -> (ExitStatus, String) {
        self.output_of(self.command_line(args), extra).await
    }

    /// Runs `flummux <args>` as a program in a pane would: no `-L`, the
    /// server found from `$FLUMMUX` and the pane from `$FLUMMUX_PANE`.
    pub(crate) async fn run_in_pane_env(
        &self,
        args: &[&str],
        pane: Option<&str>,
    ) -> (ExitStatus, String) {
        let (invocation, vars) = self.in_pane(args, pane);
        self.output_of(invocation, &borrowed(&vars)).await
    }

    /// `flummux <args>` as a program in a pane would run it, and the
    /// variables every pane has that name its server and, given `pane`, the
    /// pane itself.
    fn in_pane(&self, args: &[&str], pane: Option<&str>) -> (Vec<OsString>, Vec<(&str, String)>) {
        let server = format!("{},1", self.socket_path().display());
        let mut vars = vec![("FLUMMUX", server)];
        vars.extend(pane.map(|pane| ("FLUMMUX_PANE", pane.to_owned())));
        let mut invocation: Vec<OsString> = vec![env!("CARGO_BIN_EXE_flummux").into()];
        invocation.extend(args.iter().map(OsString::from));
        (invocation, vars)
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
        let output = self.piped(&invocation, extra).await;
        status_and_stderr(&output)
    }

    /// Runs `flummux -L <socket> <args>` to completion as a script would,
    /// with stdout and stderr piped, and returns everything it produced.
    pub(crate) async fn script(&self, args: &[&str]) -> Output {
        self.piped(&self.command_line(args), &[]).await
    }

    /// Like [`Harness::script`], but checks the command succeeded and wrote
    /// nothing to stderr, and returns what it printed.
    pub(crate) async fn script_ok(&self, args: &[&str]) -> String {
        self.quiet_output(&self.command_line(args)).await
    }

    /// Like [`Harness::script`], but checks the command exited 1 and printed
    /// nothing, and returns what it wrote to stderr.
    pub(crate) async fn script_err(&self, args: &[&str]) -> String {
        let out = self.script(args).await;
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(out.stdout.is_empty(), "{out:?}");
        String::from_utf8_lossy(&out.stderr).into_owned()
    }

    /// Like [`Harness::script_ok`], but `flummux` is run in `dir`.
    pub(crate) async fn script_ok_in(&self, dir: &Path, args: &[&str]) -> String {
        let mut shell: Vec<OsString> = vec![
            "/bin/sh".into(),
            "-c".into(),
            "cd \"$0\" && exec \"$@\"".into(),
            dir.into(),
        ];
        shell.extend(self.command_line(args));
        self.quiet_output(&shell).await
    }

    /// Runs `invocation` to completion, checks it succeeded and wrote
    /// nothing to stderr, and returns what it printed.
    async fn quiet_output(&self, invocation: &[OsString]) -> String {
        let out = self.piped(invocation, &[]).await;
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success() && stderr.is_empty(),
            "{invocation:?}: {}: {stderr}",
            out.status
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// Runs `flummux -L <socket> <args>` with its stdout a pipe whose reader
    /// has already closed, as when `| head -1` has read all it wants, and
    /// returns how it exited and what it wrote to stderr.
    pub(crate) async fn script_to_closed_reader(&self, args: &[&str]) -> (ExitStatus, String) {
        let output = self
            .finished(
                &self.command_line(args),
                &[],
                closed_reader(),
                Stdio::piped(),
            )
            .await;
        status_and_stderr(&output)
    }

    /// Runs `flummux -L <socket> <args>` to completion where every write to a
    /// file fails, as on a full disk, with `stderr` as its stderr. Returns how
    /// it exited and what it wrote to stderr, which is empty unless `stderr` is
    /// [`Stdio::piped`].
    pub(crate) async fn run_unable_to_log(
        &self,
        args: &[&str],
        extra: &[(&str, &str)],
        stderr: Stdio,
    ) -> (ExitStatus, String) {
        let shell = self.under_shell("trap '' XFSZ; ulimit -f 0; exec \"$@\"", args);
        let output = self.finished(&shell, extra, Stdio::null(), stderr).await;
        status_and_stderr(&output)
    }

    /// Creates the detached session `name`, whose one pane runs the shell
    /// script `script`, and checks that went quietly.
    pub(crate) async fn new_detached_session(&self, name: &str, script: &str) {
        let args = [
            "new-session",
            "-d",
            "-s",
            name,
            "--",
            "/bin/sh",
            "-c",
            script,
        ];
        let out = self.script_ok(&args).await;
        assert_eq!(out, "", "a detached create prints nothing");
    }

    /// Checks that `name` is the one session left, then stops the server
    /// and waits for it to exit.
    pub(crate) async fn end_with_only_session(&self, name: &str) {
        let sessions = self
            .script_ok(&["list-sessions", "-F", "#{session_name}"])
            .await;
        assert_eq!(sessions, format!("{name}\n"));
        self.stop_server().await;
    }

    /// Stops the server and waits for it to exit.
    pub(crate) async fn stop_server(&self) {
        self.script_ok(&["kill-server"]).await;
        self.server_exits().await;
    }

    /// Stops the server from the command line and checks that `term`, its
    /// one attached client, says so and exits cleanly. `term` is held, so
    /// its last words survive it exiting while `kill-server` runs.
    pub(crate) async fn stop_server_under(&self, mut term: Terminal) {
        self.script_ok(&["kill-server"]).await;
        term.release_after("[server exited]").await;
        self.server_exits().await;
    }

    /// Runs `invocation` to completion with no input and both output
    /// streams piped.
    async fn piped(&self, invocation: &[OsString], extra: &[(&str, &str)]) -> Output {
        self.finished(invocation, extra, Stdio::piped(), Stdio::piped())
            .await
    }

    /// Runs `invocation` to completion with no input, `stdout` as its stdout
    /// and `stderr` as its stderr. What is returned of each is empty unless
    /// it is [`Stdio::piped`].
    async fn finished(
        &self,
        invocation: &[OsString],
        extra: &[(&str, &str)],
        stdout: Stdio,
        stderr: Stdio,
    ) -> Output {
        let child = self
            .process(invocation, extra)
            .stdin(Stdio::null())
            .stdout(stdout)
            .stderr(stderr)
            .kill_on_drop(true)
            .spawn()
            .expect("start flummux");
        timeout(GUARD, child.wait_with_output())
            .await
            .expect("exits in time")
            .expect("wait for flummux")
    }

    /// Starts the server with `args`, and `stdin` as its stdin: for one a
    /// client starts, the pipe that client holds the other end of.
    pub(crate) fn start_server(&self, args: &[&str], stdin: impl Into<Stdio>) -> Child {
        self.process(&self.command_line(args), &[])
            .stdin(stdin)
            .kill_on_drop(true)
            .spawn()
            .expect("start flummux")
    }

    /// Waits until the server has exited and removed its socket.
    pub(crate) async fn server_exits(&self) {
        let socket = self.socket_path();
        let gone = async {
            while socket.try_exists().expect("stat the socket") {
                tokio::task::yield_now().await;
            }
        };
        timeout(GUARD, gone).await.expect("the server exits");
    }

    /// Everything the server has logged so far.
    pub(crate) fn server_log(&self) -> String {
        let file = format!("{}.log", self.socket);
        std::fs::read_to_string(self.dir.path().join("flummux").join(file)).unwrap_or_default()
    }

    /// Waits until the server's log contains `needle`.
    pub(crate) async fn server_logs(&self, needle: &str) {
        let logged = async {
            while !self.server_log().contains(needle) {
                tokio::task::yield_now().await;
            }
        };
        timeout(GUARD, logged)
            .await
            .unwrap_or_else(|_| panic!("{needle:?} is not logged: {}", self.server_log()));
    }

    /// The pid the server logged when it started, if it did.
    pub(crate) fn server_pid(&self) -> Option<Pid> {
        let log = self.server_log();
        let line = log.lines().rev().find(|l| l.contains("server starting"))?;
        let pid = line.split("pid=").nth(1)?.split_whitespace().next()?;
        Pid::from_raw(pid.parse().ok()?)
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        // A test that failed halfway must not leave its server behind. The
        // socket's presence says the server is still ours to stop.
        if !self.socket_path().exists() {
            return;
        }
        if let Some(pid) = self.server_pid() {
            let _ = kill_process(pid, Signal::TERM);
        }
    }
}

/// How a process exited and what it wrote to stderr.
fn status_and_stderr(output: &Output) -> (ExitStatus, String) {
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    (output.status, stderr)
}

/// The writing end of a pipe whose reader has already closed.
pub(crate) fn closed_reader() -> Stdio {
    let (reader, writer) = std::io::pipe().expect("create a pipe");
    drop(reader);
    writer.into()
}

/// A pipe with no room left: its reading end, for the caller to keep and not
/// read, and its writing end, where a write blocks.
pub(crate) fn full_pipe() -> (PipeReader, Stdio) {
    let (reader, mut writer) = std::io::pipe().expect("create a pipe");
    let flags = fcntl_getfl(&writer).expect("read the pipe's flags");
    fcntl_setfl(&writer, flags | OFlags::NONBLOCK).expect("make writes fail when full");
    while writer.write(&[0; 512]).is_ok() {}
    fcntl_setfl(&writer, flags).expect("make writes block again");
    (reader, writer.into())
}

/// `vars` as the borrowed pairs [`Harness::process`] takes.
fn borrowed<'a>(vars: &'a [(&'a str, String)]) -> Vec<(&'a str, &'a str)> {
    vars.iter().map(|(k, v)| (*k, v.as_str())).collect()
}

/// A `flummux` process on a PTY, and everything it has written so far.
pub(crate) struct Terminal {
    pub(crate) reader: PtyReader,
    pub(crate) writer: PtyWriter,
    pub(crate) child: Child,
    seen: Vec<u8>,
}

impl Terminal {
    /// Reads until the output so far contains `needle`.
    ///
    /// The client draws only the cells that change, so text drawn over blanks
    /// that were already there comes a word at a time, with cursor moves in
    /// between. Wait for such text with [`Terminal::read_until_screen`].
    pub(crate) async fn read_until(&mut self, needle: &str) {
        self.read_until_from(0, needle).await;
    }

    /// Reads until what is written from now on contains `needle`.
    #[cfg(feature = "mcp")]
    pub(crate) async fn read_until_next(&mut self, needle: &str) {
        self.read_until_from(self.seen.len(), needle).await;
    }

    /// Reads until the output from byte `from` on contains `needle`.
    async fn read_until_from(&mut self, from: usize, needle: &str) {
        let read = async {
            while !String::from_utf8_lossy(&self.seen[from..]).contains(needle) {
                self.read_more(needle).await;
            }
        };
        timeout(GUARD, read)
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for {needle:?}: {:?}", self.output()));
    }

    /// Reads what the process writes next, which must come before the output
    /// ends, as `wanted` has not been seen yet.
    async fn read_more(&mut self, wanted: &str) {
        let mut chunk = [0; 4096];
        let n = self.reader.read(&mut chunk).await.expect("read the pty");
        assert_ne!(n, 0, "EOF before {wanted:?}: {:?}", self.output());
        self.seen.extend_from_slice(&chunk[..n]);
    }

    /// Reads until the screen that everything written so far draws, as one
    /// string a row without trailing blanks, is one `shown` accepts.
    pub(crate) async fn read_until_screen(&mut self, shown: impl Fn(&[String]) -> bool) {
        let read = async {
            while !shown(&self.screen()) {
                self.read_more("the screen").await;
            }
        };
        timeout(GUARD, read)
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for the screen: {:#?}", self.screen()));
    }

    /// The rows of the screen that everything written so far draws, without
    /// their trailing blanks.
    pub(crate) fn screen(&self) -> Vec<String> {
        let mut host = LonePane::new(Size::new(SIZE.cols, SIZE.rows), 0);
        host.feed(&self.seen);
        let row = |cells: &[Cell]| {
            let text: String = cells.iter().map(|cell| cell.ch).collect();
            text.trim_end().to_owned()
        };
        host.cells()
            .chunks(usize::from(SIZE.cols))
            .map(row)
            .collect()
    }

    pub(crate) fn output(&self) -> String {
        String::from_utf8_lossy(&self.seen).into_owned()
    }

    /// Sends EOF to the pane's `cat`, which ends its session, and checks the
    /// client says so and exits cleanly.
    pub(crate) async fn end_session(&mut self) {
        self.write(b"\x04").await;
        self.read_until("[exited]").await;
        assert!(self.finish().await.success());
    }

    pub(crate) async fn write(&mut self, bytes: &[u8]) {
        self.writer.write_all(bytes).await.expect("write the pty");
    }

    /// For a terminal from [`Harness::run_held`] or
    /// [`Harness::run_held_beside`]: reads until `flummux` has exited and
    /// its shell has printed [`HELD`], then lets the shell exit, and
    /// returns everything written and how `flummux` exited.
    pub(crate) async fn release(&mut self) -> (String, ExitStatus) {
        self.read_until(HELD).await;
        let out = self.output();
        self.write(b"\n").await;
        (out, self.finish().await)
    }

    /// Like [`Terminal::release`], but checks `flummux` wrote `last` and
    /// exited cleanly.
    pub(crate) async fn release_after(&mut self, last: &str) {
        let (out, status) = self.release().await;
        assert!(out.contains(last), "no {last:?} in {out:?}");
        assert!(status.success(), "{status}: {out:?}");
    }

    /// The process id of the `flummux` that [`Harness::run_held_beside`]
    /// started, which its shell prints first.
    pub(crate) async fn beside_pid(&mut self) -> Pid {
        self.read_until(BESIDE).await;
        let out = self.output();
        let digits = out.split(BESIDE).next().unwrap_or_default();
        let pid = digits.parse().ok().and_then(Pid::from_raw);
        pid.unwrap_or_else(|| panic!("no process id before {BESIDE:?}: {out:?}"))
    }

    /// Closes the terminal, which is a real hang-up: the kernel sends the
    /// client SIGHUP. Reports how the client exited.
    pub(crate) async fn hang_up(self) -> ExitStatus {
        let Terminal {
            reader,
            writer,
            mut child,
            ..
        } = self;
        drop((reader, writer));
        let status = timeout(GUARD, child.wait()).await;
        status.expect("exits in time").expect("wait succeeds")
    }

    /// Reads to the end of the output, then reports how the process exited.
    pub(crate) async fn finish(&mut self) -> ExitStatus {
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
