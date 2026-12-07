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

    /// Calls the tool `name` with `arguments`, a JSON object, and returns
    /// the response.
    pub(crate) async fn call(&mut self, name: &str, arguments: &str) -> String {
        let params = format!(r#"{{"name":"{name}","arguments":{arguments}}}"#);
        self.request("tools/call", &params).await
    }

    /// Calls `split-window` with `arguments`, a JSON object, and returns the
    /// response.
    pub(crate) async fn split(&mut self, arguments: &str) -> String {
        self.call("split-window", arguments).await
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
