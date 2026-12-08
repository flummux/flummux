//! The bridge driver: `flummux mcp` spoken to as an agent host would,
//! compiled only with the `mcp` feature.

use std::ffi::OsString;
use std::process::{ExitStatus, Stdio};

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout};
use tokio::time::timeout;

use super::{GUARD, Harness, borrowed};

impl Harness {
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

    /// Like [`Harness::bridge`], but the bridge logs to its stderr as
    /// `FLUMMUX_LOG` sets out in `filter`, for [`Bridge::logged`].
    pub(crate) fn logging_bridge(&self, filter: &str) -> Bridge {
        self.start_bridge(&self.command_line(&["mcp"]), &[("FLUMMUX_LOG", filter)])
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
            stderr: BufReader::new(child.stderr.take().expect("piped stderr")),
            err: String::new(),
            child,
            out: String::new(),
            unclaimed: Vec::new(),
            next_id: 1,
        }
    }

    /// Waits until the server has logged `count` lines that each hold every
    /// one of `parts`: how a test learns that the server has handled a
    /// request whose reply comes later.
    pub(crate) async fn logged(&self, parts: &[&str], count: usize) {
        let matching = |log: &str| {
            log.lines()
                .filter(|line| parts.iter().all(|part| line.contains(part)))
                .count()
        };
        let logged = async {
            while matching(&self.server_log()) < count {
                tokio::task::yield_now().await;
            }
        };
        timeout(GUARD, logged).await.unwrap_or_else(|_| {
            panic!(
                "the server never logged {count} of {parts:?}: {}",
                self.server_log()
            )
        });
    }

    /// Runs `flummux -L <socket> mcp` with piped stdio, sends it nothing,
    /// and returns how it exited, what it wrote to stdout and what it wrote
    /// to stderr.
    pub(crate) async fn run_mcp(&self) -> (ExitStatus, String, String) {
        self.bridge().finish().await
    }
}

/// A `flummux mcp` process, spoken to as an agent host would: one JSON-RPC
/// message per line on its stdin and stdout.
pub(crate) struct Bridge {
    child: Child,
    /// Open until [`Bridge::close_input`]: end of input is a clean exit.
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    stderr: BufReader<ChildStderr>,
    /// What [`Bridge::logged`] has read of the bridge's stderr so far.
    err: String,
    /// Everything the bridge has written to stdout so far.
    out: String,
    /// Lines read while looking for another request's response, kept for
    /// [`Bridge::response`].
    unclaimed: Vec<String>,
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
        let id = self.start(method, params).await;
        self.response(id).await
    }

    /// Sends request `method` with `params`, a JSON object, without waiting
    /// for its response, and returns its id.
    pub(crate) async fn start(&mut self, method: &str, params: &str) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let request =
            format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"{method}","params":{params}}}"#);
        self.send(&request).await;
        id
    }

    /// Sends notification `method` with `params`, a JSON object.
    pub(crate) async fn notify(&mut self, method: &str, params: &str) {
        let notification = format!(r#"{{"jsonrpc":"2.0","method":"{method}","params":{params}}}"#);
        self.send(&notification).await;
    }

    /// The line of the response to request `id`. Lines for other requests
    /// read on the way are kept for their own turn.
    pub(crate) async fn response(&mut self, id: u64) -> String {
        let prefix = format!(r#"{{"jsonrpc":"2.0","id":{id},"#);
        if let Some(at) = self.unclaimed.iter().position(|l| l.starts_with(&prefix)) {
            return self.unclaimed.remove(at);
        }
        let read = async {
            loop {
                let line = self.read_line().await;
                if line.starts_with(&prefix) {
                    return line;
                }
                self.unclaimed.push(line);
            }
        };
        timeout(GUARD, read)
            .await
            .unwrap_or_else(|_| panic!("no response to request {id}: {:?}", self.out))
    }

    /// Whether any line the bridge has written so far answers request `id`.
    pub(crate) fn answered(&self, id: u64) -> bool {
        let prefix = format!(r#"{{"jsonrpc":"2.0","id":{id},"#);
        self.out.lines().any(|line| line.starts_with(&prefix))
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

    /// Calls the tool `name` with `arguments`, a JSON object, and returns
    /// the response.
    pub(crate) async fn call(&mut self, name: &str, arguments: &str) -> String {
        let id = self.start_call(name, arguments).await;
        self.response(id).await
    }

    /// Calls the tool `name` with `arguments`, a JSON object, without
    /// waiting for its response, and returns the call's id.
    pub(crate) async fn start_call(&mut self, name: &str, arguments: &str) -> u64 {
        let params = format!(r#"{{"name":"{name}","arguments":{arguments}}}"#);
        self.start("tools/call", &params).await
    }

    /// Calls `split-window` with `arguments`, a JSON object, and returns the
    /// response.
    pub(crate) async fn split(&mut self, arguments: &str) -> String {
        self.call("split-window", arguments).await
    }

    /// Reads the bridge's stderr until it holds `count` lines with `needle`:
    /// what a [`Harness::logging_bridge`] logged.
    pub(crate) async fn logged(&mut self, needle: &str, count: usize) {
        let read = async {
            while self.err.matches(needle).count() < count {
                let n = self
                    .stderr
                    .read_line(&mut self.err)
                    .await
                    .expect("read the bridge's stderr");
                assert_ne!(n, 0, "the bridge's stderr ended: {:?}", self.err);
            }
        };
        timeout(GUARD, read).await.unwrap_or_else(|_| {
            panic!(
                "the bridge never logged {count} of {needle:?}: {}",
                self.err
            )
        });
    }

    /// Closes the bridge's stdin, as an agent host does when it is done.
    pub(crate) fn close_input(&mut self) {
        self.stdin = None;
    }

    /// Waits for the bridge to exit, and returns how it exited, everything
    /// it wrote to stdout and what it wrote to stderr.
    pub(crate) async fn finish(mut self) -> (ExitStatus, String, String) {
        let mut rest = String::new();
        let mut stderr = std::mem::take(&mut self.err);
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
