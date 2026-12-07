//! What every end-to-end test runs on: a private directory for the test's
//! server, the `flummux` processes it starts, and the hang guard.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::{ExitStatus, Output, Stdio};
use std::time::Duration;

use flummux_pty::{PtyCommand, PtyReader, PtySize, PtyWriter, spawn};
use rustix::process::{Pid, Signal, kill_process};
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout};
use tokio::time::timeout;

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

    /// Writes `text` as the default config file.
    pub(crate) fn write_default_config(&self, text: &str) {
        let dir = self.config_home().join("flummux");
        std::fs::create_dir_all(&dir).expect("create the config directory");
        std::fs::write(dir.join("config.toml"), text).expect("write the config");
    }

    pub(crate) fn socket_path(&self) -> PathBuf {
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
        self.run_under_shell("\"$@\"; status=$?", args)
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
    pub(crate) async fn run_to_end(&self, args: &[&str]) -> (ExitStatus, String) {
        self.output_of(self.command_line(args), &[]).await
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
        (
            output.status,
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    }

    /// Runs `flummux -L <socket> <args>` to completion as a script would,
    /// with stdout and stderr piped, and returns everything it produced.
    pub(crate) async fn script(&self, args: &[&str]) -> Output {
        self.piped(&self.command_line(args), &[]).await
    }

    /// Like [`Harness::script`], but checks the command succeeded and wrote
    /// nothing to stderr, and returns what it printed.
    pub(crate) async fn script_ok(&self, args: &[&str]) -> String {
        let out = self.script(args).await;
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success() && stderr.is_empty(),
            "{args:?}: {}: {stderr}",
            out.status
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// Runs `flummux -L <socket> <args>` with its stdout a pipe whose reader
    /// has already closed, as when `| head -1` has read all it wants, and
    /// returns how it exited and what it wrote to stderr.
    pub(crate) async fn script_to_closed_reader(&self, args: &[&str]) -> (ExitStatus, String) {
        let (reader, writer) = std::io::pipe().expect("create a pipe");
        drop(reader);
        let output = self
            .finished(&self.command_line(args), &[], writer.into())
            .await;
        (
            output.status,
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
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

    /// Runs `invocation` to completion with no input and both output
    /// streams piped.
    async fn piped(&self, invocation: &[OsString], extra: &[(&str, &str)]) -> Output {
        self.finished(invocation, extra, Stdio::piped()).await
    }

    /// Runs `invocation` to completion with no input, `stdout` as its
    /// stdout and stderr piped. The returned stdout is empty unless `stdout`
    /// is a pipe.
    async fn finished(
        &self,
        invocation: &[OsString],
        extra: &[(&str, &str)],
        stdout: Stdio,
    ) -> Output {
        let child = self
            .process(invocation, extra)
            .stdin(Stdio::null())
            .stdout(stdout)
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .expect("start flummux");
        timeout(GUARD, child.wait_with_output())
            .await
            .expect("exits in time")
            .expect("wait for flummux")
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

    /// Starts `flummux -L <socket> mcp`, as an agent host outside any pane
    /// would.
    pub(crate) fn bridge(&self) -> Bridge {
        self.start_bridge(&self.command_line(&["mcp"]), &[])
    }

    /// Starts `flummux mcp` as an agent host running in pane `pane` would.
    pub(crate) fn bridge_in_pane(&self, pane: &str) -> Bridge {
        let (invocation, vars) = self.in_pane(&["mcp"], Some(pane));
        self.start_bridge(&invocation, &borrowed(&vars))
    }

    fn start_bridge(&self, invocation: &[OsString], extra: &[(&str, &str)]) -> Bridge {
        let mut child = self
            .process(invocation, extra)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .expect("start flummux mcp");
        Bridge {
            stdin: child.stdin.take(),
            stdout: BufReader::new(child.stdout.take().expect("piped stdout")),
            stderr: child.stderr.take().expect("piped stderr"),
            child,
            out: String::new(),
            next_id: 1,
        }
    }

    /// Runs `flummux -L <socket> mcp` with piped stdio, sends it nothing,
    /// and returns how it exited, what it wrote to stdout and what it wrote
    /// to stderr.
    pub(crate) async fn run_mcp(&self) -> (ExitStatus, String, String) {
        self.bridge().finish().await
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
    pub(crate) async fn read_until(&mut self, needle: &str) {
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

/// A `flummux mcp` process, spoken to as an agent host would: one JSON-RPC
/// message per line on its stdin and stdout.
pub(crate) struct Bridge {
    child: Child,
    /// Open until [`Bridge::close_input`]: end of input is a clean exit.
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    stderr: ChildStderr,
    /// Everything the bridge has written to stdout so far.
    out: String,
    next_id: u64,
}

impl Bridge {
    async fn send(&mut self, message: &str) {
        let stdin = self.stdin.as_mut().expect("the bridge's stdin is open");
        let line = format!("{message}\n");
        stdin
            .write_all(line.as_bytes())
            .await
            .expect("write to the bridge");
    }

    /// Sends request `method` with `params`, a JSON object, and returns the
    /// line of the response to it.
    pub(crate) async fn request(&mut self, method: &str, params: &str) -> String {
        let id = self.next_id;
        self.next_id += 1;
        let request =
            format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"{method}","params":{params}}}"#);
        self.send(&request).await;
        let response = format!(r#"{{"jsonrpc":"2.0","id":{id},"#);
        let read = async {
            loop {
                let line = self.read_line().await;
                if line.starts_with(&response) {
                    return line;
                }
            }
        };
        timeout(GUARD, read)
            .await
            .unwrap_or_else(|_| panic!("no response to {request}: {:?}", self.out))
    }

    /// The next line on stdout, without its newline.
    async fn read_line(&mut self) -> String {
        let mut line = String::new();
        let n = self
            .stdout
            .read_line(&mut line)
            .await
            .expect("read the bridge's stdout");
        assert_ne!(n, 0, "the bridge's stdout ended: {:?}", self.out);
        self.out.push_str(&line);
        line.trim_end_matches('\n').to_owned()
    }

    /// Initialises the MCP session, as `e2e-agent`, and returns the
    /// response to `initialize`.
    pub(crate) async fn initialize(&mut self) -> String {
        let params = r#"{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"e2e-agent","version":"1"}}"#;
        let response = self.request("initialize", params).await;
        self.send(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
            .await;
        response
    }

    /// Calls `split-window` with `arguments`, a JSON object, and returns the
    /// response.
    pub(crate) async fn split(&mut self, arguments: &str) -> String {
        let params = format!(r#"{{"name":"split-window","arguments":{arguments}}}"#);
        self.request("tools/call", &params).await
    }

    /// Closes the bridge's stdin, as an agent host does when it is done.
    pub(crate) fn close_input(&mut self) {
        self.stdin = None;
    }

    /// Waits for the bridge to exit, and returns how it exited, everything
    /// it wrote to stdout and what it wrote to stderr.
    pub(crate) async fn finish(mut self) -> (ExitStatus, String, String) {
        let mut rest = String::new();
        let mut stderr = String::new();
        let ended = async {
            let (out, err, status) = tokio::join!(
                self.stdout.read_to_string(&mut rest),
                self.stderr.read_to_string(&mut stderr),
                self.child.wait(),
            );
            out.expect("read the bridge's stdout");
            err.expect("read the bridge's stderr");
            status.expect("wait for flummux mcp")
        };
        let status = timeout(GUARD, ended)
            .await
            .unwrap_or_else(|_| panic!("flummux mcp did not exit: {:?}", self.out));
        self.out.push_str(&rest);
        (status, self.out, stderr)
    }
}
