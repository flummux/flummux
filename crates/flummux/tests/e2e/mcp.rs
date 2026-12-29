//! `flummux mcp` end to end: the bridge an agent host starts, speaking MCP
//! by hand on its stdin and stdout, against a real server or one that stands
//! in for it.

use rustix::process::{Signal, kill_process};
use tokio::time::timeout;

use crate::harness::{Bridge, GUARD, Harness, NEW_DETACHED, Terminal};

mod activity;
mod boxes;
mod command_line;
mod questions;
mod tools;
mod wait;

/// What the default `[agents]` policy tells an agent that asks for focus.
const FOCUS_DENIED: &str =
    "pane.focus denied: agents may not move a human's focus unless allowed in [agents] allow";
/// What an agent gets for a split with no target when it has no pane.
const NO_TARGET: &str = "no target pane: this agent was not started inside a pane";
/// What an agent at its `[agents] pane-limit` gets for another split.
const PANE_LIMIT: &str =
    "pane.split denied: agents may not own more panes at once than [agents] pane-limit allows";
/// A pane command that prints [`MARK`], which its own text does not contain,
/// so an attached client that shows it shows that the command ran.
const MARKING: &str = r#"["/bin/sh","-c","printf 'agent-%s' made; exec cat"]"#;
const MARK: &str = "agent-made";
/// `split-window` arguments that split `%0` and run `cat` in the new pane.
const SPLIT_FIRST: &str = r#"{"target":"%0","command":["/bin/sh","-c","exec cat"]}"#;
/// The same, without a target.
const SPLIT_HERE: &str = r#"{"command":["/bin/sh","-c","exec cat"]}"#;

/// Starts a server with one detached session, whose one pane is `%0`.
async fn start_session(h: &Harness) {
    let (status, stderr) = h.run_to_end(NEW_DETACHED).await;
    assert!(status.success(), "{stderr}");
}

/// Starts a server with one session, whose one pane is `%0`, and a client
/// attached to it.
async fn attached_session(h: &Harness) -> Terminal {
    start_session(h).await;
    let mut term = h.run(&["attach"], &[]);
    term.read_until("READY").await;
    term
}

/// Starts a bridge that splits `%0` into a pane running [`MARKING`], which
/// has the id `made`, and waits until `term` shows the pane's output.
async fn marked_split(h: &Harness, term: &mut Terminal, made: &str) -> Bridge {
    let mut bridge = h.bridge();
    bridge.initialize().await;
    let arguments = format!(r#"{{"target":"%0","command":{MARKING}}}"#);
    assert_made(&bridge.split(&arguments).await, made);
    term.read_until(MARK).await;
    bridge
}

/// Captures `pane`, as a person would, until it shows `shown`, and returns
/// the capture.
async fn capture_showing(h: &Harness, pane: &str, shown: &str) -> String {
    let reading = async {
        loop {
            let capture = h.script_ok(&["capture-pane", "-p", "-t", pane]).await;
            if capture.contains(shown) {
                return capture;
            }
        }
    };
    timeout(GUARD, reading)
        .await
        .unwrap_or_else(|_| panic!("{pane} never showed {shown:?}"))
}

/// Asserts that `response` is a tool result that made pane `pane`, both as
/// structured content and as text.
fn assert_made(response: &str, pane: &str) {
    assert!(response.contains(r#""isError":false"#), "{response}");
    let structured = format!(r#""structuredContent":{{"pane":"{pane}"}}"#);
    assert!(response.contains(&structured), "{response}");
    let text = format!(r#""text":"{{\"pane\":\"{pane}\"}}""#);
    assert!(response.contains(&text), "{response}");
}

/// Asserts that `response` is a tool result that succeeded.
fn assert_ok(response: &str) {
    assert!(response.contains(r#""isError":false"#), "{response}");
}

/// Asserts that `response` is a tool error whose text is `text`.
fn assert_tool_error(response: &str, text: &str) {
    assert!(response.contains(r#""isError":true"#), "{response}");
    assert!(
        response.contains(&format!(r#""text":"{text}""#)),
        "{response}"
    );
}

#[tokio::test]
async fn an_agent_splits_a_pane_a_client_sees() {
    let h = Harness::new("mcp-split");
    let mut term = attached_session(&h).await;
    marked_split(&h, &mut term, "%1").await;
}

#[tokio::test]
async fn a_denied_split_is_a_tool_error_with_the_policys_reason() {
    let h = Harness::new("mcp-deny");
    start_session(&h).await;
    let mut bridge = h.bridge();
    bridge.initialize().await;
    let focusing = r#"{"target":"%0","focus":true}"#;
    assert_tool_error(&bridge.split(focusing).await, FOCUS_DENIED);
    assert_made(&bridge.split(SPLIT_FIRST).await, "%1");
}

#[tokio::test]
async fn a_split_with_no_target_splits_the_pane_the_agent_runs_in() {
    let h = Harness::new("mcp-origin");
    start_session(&h).await;
    let mut inside = h.bridge_in_pane("%0");
    inside.initialize().await;
    assert_made(&inside.split(SPLIT_HERE).await, "%1");

    let mut outside = h.bridge();
    outside.initialize().await;
    assert_tool_error(&outside.split(SPLIT_HERE).await, NO_TARGET);
}

#[tokio::test]
async fn a_killed_server_ends_the_bridge_with_one_line_and_whole_messages() {
    let h = Harness::new("mcp-killed");
    start_session(&h).await;
    let mut bridge = h.bridge();
    bridge.initialize().await;
    assert_made(&bridge.split(SPLIT_FIRST).await, "%1");

    let server = h.server_pid().expect("the server logged its pid");
    kill_process(server, Signal::KILL).expect("kill the server");
    // A killed server leaves its socket behind; without it the harness has
    // no server left to stop.
    std::fs::remove_file(h.socket_path()).expect("remove the dead server's socket");
    let (status, stdout, stderr) = bridge.finish().await;
    assert!(!status.success(), "{status:?}");
    assert_eq!(stderr, "flummux: the flummux server went away\n");
    assert!(stdout.ends_with('\n'), "{stdout:?}");
    for line in stdout.lines() {
        assert!(line.starts_with('{') && line.ends_with('}'), "{stdout:?}");
    }
}

#[tokio::test]
async fn two_bridges_are_two_agents_each_with_its_own_pane_limit() {
    let h = Harness::new("mcp-two");
    h.write_default_config("[agents]\npane-limit = 1\n");
    start_session(&h).await;
    let mut first = h.bridge();
    first.initialize().await;
    let mut second = h.bridge();
    second.initialize().await;
    assert_made(&first.split(SPLIT_FIRST).await, "%1");
    assert_tool_error(&first.split(SPLIT_FIRST).await, PANE_LIMIT);
    assert_made(&second.split(SPLIT_FIRST).await, "%2");
}

#[tokio::test]
async fn an_agents_pane_has_its_border_in_the_highlight_colour() {
    const HIGHLIGHT: &str = "\x1b[38;2;11;12;13m";
    let h = Harness::new("mcp-border");
    h.write_default_config(
        "[options]\n\
         pane-highlight-colour = \"#0b0c0d\"\n\
         pane-highlight-pulse = []\n\
         default-command = \"printf 'human-%s' made; exec cat\"\n",
    );
    let mut term = attached_session(&h).await;
    let (status, stderr) = h.run_in_pane_env(&["split-window", "-h"], Some("%0")).await;
    assert!(status.success(), "{stderr}");
    term.read_until("human-made").await;
    assert!(!term.output().contains(HIGHLIGHT), "{:?}", term.output());

    let _bridge = marked_split(&h, &mut term, "%2").await;
    term.read_until(HIGHLIGHT).await;
}

#[tokio::test]
async fn an_agent_highlights_its_own_pane_in_the_highlight_pane_colour_but_not_a_persons() {
    const ASKED: &str = "\x1b[38;2;14;15;16m";
    const DENIED: &str = "pane.highlight denied: agents may not highlight a pane they did not create unless allowed in [agents] allow";
    let h = Harness::new("mcp-asked");
    h.write_default_config(
        "[options]\nhighlight-pane-colour = \"#0e0f10\"\npane-highlight-pulse = []\n",
    );
    let mut term = attached_session(&h).await;
    let mut bridge = marked_split(&h, &mut term, "%1").await;
    assert!(!term.output().contains(ASKED), "{:?}", term.output());

    let own = bridge
        .call("highlight-pane", r#"{"target":"%1","duration":10}"#)
        .await;
    assert_ok(&own);
    term.read_until(ASKED).await;
    let theirs = bridge.call("highlight-pane", r#"{"target":"%0"}"#).await;
    assert_tool_error(&theirs, DENIED);
}

#[tokio::test]
async fn mcp_starts_a_server_when_none_is_running() {
    let h = Harness::new("mcp-start");
    let mut bridge = h.bridge();
    let response = bridge.initialize().await;
    let named = r#""serverInfo":{"name":"flummux","#;
    assert!(response.contains(named), "{response}");
    assert_tool_error(&bridge.split(SPLIT_HERE).await, NO_TARGET);
    bridge.close_input();
    let (status, _, stderr) = bridge.finish().await;
    assert!(status.success(), "{status:?}: {stderr}");
    assert_eq!(stderr, "");
    h.server_exits().await;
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

/// Regression: in a pane of the server `-L` names, the bridge started none.
#[tokio::test]
async fn mcp_starts_the_server_dash_l_names_even_from_that_servers_own_pane() {
    let h = Harness::new("mcp-own-named");
    let gone = format!("{},1", h.socket_path().display());
    let pane = [("FLUMMUX", gone.as_str()), ("FLUMMUX_PANE", "%0")];
    let (status, stderr) = h.run_to_end_with(&["mcp"], &pane).await;
    assert!(status.success() && stderr.is_empty(), "{status}: {stderr}");
    assert!(
        h.server_log().contains("listening"),
        "no server was started"
    );
    h.server_exits().await;
}
