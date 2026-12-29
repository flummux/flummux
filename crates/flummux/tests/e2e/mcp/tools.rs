//! The tools end to end: an agent drives a pane it made, is refused what the
//! default policy keeps for people, lists what exists, and acts where a
//! person sees it, and the guide has a row for every tool it lists.

use tokio::time::timeout;

use super::{
    SPLIT_FIRST, assert_made, assert_ok, assert_tool_error, capture_showing, start_session,
};
use crate::harness::{GUARD, Harness, READY_THEN_CAT};

/// Every tool the bridge offers, sorted.
const TOOLS: [&str; 39] = [
    "await-prompt",
    "break-pane",
    "capture-pane",
    "delete-buffer",
    "detach-client",
    "display-message",
    "highlight-pane",
    "join-pane",
    "kill-pane",
    "kill-server",
    "kill-session",
    "kill-window",
    "list-buffers",
    "list-panes",
    "list-sessions",
    "list-windows",
    "new-session",
    "new-window",
    "paste-buffer",
    "prompt-user",
    "rename-session",
    "rename-window",
    "report-state",
    "resize-pane",
    "respawn-pane",
    "rotate-window",
    "scroll-pane",
    "select-layout",
    "select-pane",
    "select-window",
    "send-keys",
    "set-buffer",
    "set-option",
    "source-file",
    "split-window",
    "swap-pane",
    "wait-for-output",
    "withdraw-prompt",
    "zoom-pane",
];
/// What the default `[agents] input` tells an agent typing into a pane it
/// did not create, as JSON text.
const INPUT_DENIED: &str = r#"pane.input denied: agents may only type into panes they created ([agents] input = \"own-panes\")"#;
/// What the default policy tells an agent reading a pane it did not create.
const READ_DENIED: &str = "pane.read denied: agents may not read a pane they did not create unless allowed in [agents] allow";
/// What the default policy tells an agent that asks to stop the server.
const KILL_SERVER_DENIED: &str =
    "server.kill denied: agents may not stop the server unless allowed in [agents] allow";
/// What the default policy tells an agent that tags a session with a pane it
/// did not create.
const OPTION_DENIED: &str = "session.option denied: agents may not set an option of a session with a pane they did not create unless allowed in [agents] allow";
/// What an agent started outside any pane gets for a report.
const NO_AGENT_PANE: &str =
    "no pane to report a state for: this agent was not started inside a pane";
/// A tool result that succeeded with nothing to say.
const DONE: &str = r#""structuredContent":{}"#;

/// The structured content of a tool result.
fn structured(response: &str) -> &str {
    let (_, content) = response
        .split_once(r#""structuredContent":"#)
        .unwrap_or_else(|| panic!("no structured content: {response}"));
    content
}

/// The one row of a listing's structured content that holds `field`. A row
/// is a flat object, so it runs from the brace before `field` to the brace
/// after it.
fn row<'a>(response: &'a str, field: &str) -> &'a str {
    let content = structured(response);
    let at = content
        .find(field)
        .unwrap_or_else(|| panic!("no {field} in {response}"));
    let start = content[..at]
        .rfind('{')
        .expect("a row opens before its field");
    let end = at
        + content[at..]
            .find('}')
            .expect("a row closes after its field");
    &content[start..=end]
}

/// Asserts that `row` holds every one of `fields`.
fn assert_row(row: &str, fields: &[&str]) {
    for field in fields {
        assert!(row.contains(field), "no {field} in {row}");
    }
}

#[tokio::test]
async fn an_agent_types_into_a_session_it_made_and_reads_the_answer() {
    let h = Harness::new("mcp-drive");
    let mut bridge = h.bridge();
    bridge.initialize().await;
    let made = bridge
        .call("new-session", r#"{"command":["/bin/sh"]}"#)
        .await;
    assert_ok(&made);
    assert_row(
        structured(&made),
        &[r#""session":"$0""#, r#""window":"@0""#, r#""pane":"%0""#],
    );

    let typing = r#"{"target":"%0","keys":[{"text":"echo hi"},{"key":"Enter"}]}"#;
    let typed = bridge.call("send-keys", typing).await;
    assert_ok(&typed);
    assert!(typed.contains(r#""output_at":"#), "{typed}");

    let reading = async {
        loop {
            let capture = bridge.call("capture-pane", r#"{"target":"%0"}"#).await;
            if capture.contains(r"\nhi\n") {
                return capture;
            }
        }
    };
    let capture = timeout(GUARD, reading)
        .await
        .expect("the pane shows hi in time");
    assert_ok(&capture);
    assert!(!capture.contains("structuredContent"), "{capture}");
    assert_eq!(capture.matches(r#"{"type":"#).count(), 1, "{capture}");
    assert!(
        capture.contains(r#""content":[{"type":"text","text":""#),
        "{capture}"
    );
}

#[tokio::test]
async fn an_agent_reports_its_state_for_the_pane_it_runs_in_alone() {
    let h = Harness::new("mcp-report");
    start_session(&h).await;
    let working = r#"{"state":"working"}"#;
    let mut inside = h.bridge_in_pane("%0");
    inside.initialize().await;
    let reported = inside.call("report-state", working).await;
    assert_ok(&reported);
    assert!(reported.contains(DONE), "{reported}");
    let mut outside = h.bridge();
    outside.initialize().await;
    let refused = outside.call("report-state", working).await;
    assert_tool_error(&refused, NO_AGENT_PANE);
}

#[tokio::test]
async fn typing_into_a_persons_pane_is_refused_and_types_nothing() {
    let h = Harness::new("mcp-input");
    h.new_detached_session("work", READY_THEN_CAT).await;
    let mut bridge = h.bridge();
    bridge.initialize().await;
    let typing = r#"{"target":"%0","keys":[{"text":"agent-typed"},{"key":"Enter"}]}"#;
    assert_tool_error(&bridge.call("send-keys", typing).await, INPUT_DENIED);

    // What the person types after the refusal reaches the pane after
    // anything the agent's call could have typed, so once it shows, the
    // agent's text would have too.
    let (status, stderr) = h
        .run_in_pane_env(&["send-keys", "person-typed", "Enter"], Some("%0"))
        .await;
    assert!(status.success(), "{stderr}");
    let capture = capture_showing(&h, "%0", "person-typed").await;
    assert!(!capture.contains("agent-typed"), "{capture}");
}

#[tokio::test]
async fn a_plain_capture_from_a_persons_pane_is_refused() {
    let h = Harness::new("mcp-read");
    start_session(&h).await;
    let mut inside = h.bridge_in_pane("%0");
    inside.initialize().await;
    assert_tool_error(&inside.call("capture-pane", "{}").await, READ_DENIED);
}

#[tokio::test]
async fn the_listings_show_what_was_made_and_which_agent_made_it() {
    let h = Harness::new("mcp-list");
    h.new_detached_session("work", READY_THEN_CAT).await;
    let mut bridge = h.bridge();
    bridge.initialize().await;
    assert_made(&bridge.split(SPLIT_FIRST).await, "%1");

    let sessions = bridge.call("list-sessions", "{}").await;
    assert_ok(&sessions);
    assert_eq!(structured(&sessions).matches(r#""session":"#).count(), 1);
    let session = row(&sessions, r#""session":"$0""#);
    assert_row(session, &[r#""name":"work""#, r#""windows":1"#]);

    let windows = bridge.call("list-windows", r#"{"target":"$0"}"#).await;
    assert_ok(&windows);
    assert_eq!(structured(&windows).matches(r#""window":"#).count(), 1);
    let window = row(&windows, r#""window":"@0""#);
    assert_row(window, &[r#""session":"$0""#, r#""panes":2"#]);

    let panes = bridge.call("list-panes", r#"{"target":"@0"}"#).await;
    assert_ok(&panes);
    assert_eq!(structured(&panes).matches(r#""pane":"#).count(), 2);
    let persons = row(&panes, r#""pane":"%0""#);
    assert_row(persons, &[r#""agent":null"#, r#""agent_label":null"#]);
    let agents = row(&panes, r#""pane":"%1""#);
    assert_row(agents, &[r#""agent":0"#, r#""agent_label":"e2e-agent""#]);
}

#[tokio::test]
async fn an_agent_that_sends_no_initialize_is_named_in_the_listing() {
    let h = Harness::new("mcp-modern");
    start_session(&h).await;
    let mut bridge = h.bridge();
    let meta = r#"{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{},"io.modelcontextprotocol/clientInfo":{"name":"modern-agent","version":"1"}}"#;
    let split = format!(r#"{{"name":"split-window","arguments":{SPLIT_FIRST},"_meta":{meta}}}"#);
    assert_made(&bridge.request("tools/call", &split).await, "%1");

    let list = format!(r#"{{"name":"list-panes","arguments":{{"target":"@0"}},"_meta":{meta}}}"#);
    let panes = bridge.request("tools/call", &list).await;
    assert_ok(&panes);
    let agents = row(&panes, r#""pane":"%1""#);
    assert_row(agents, &[r#""agent":0"#, r#""agent_label":"modern-agent""#]);
}

/// Each tool in a `tools/list` response: its name, and the rest of its
/// fields after the name's closing quote.
fn listed_tools(listing: &str) -> Vec<(&str, &str)> {
    listing
        .split(r#"{"name":""#)
        .skip(1)
        .map(|tool| tool.split_once('"').unwrap_or_default())
        .collect()
}

#[tokio::test]
async fn the_bridge_offers_exactly_its_tools_each_described_and_annotated() {
    let h = Harness::new("mcp-tools");
    let mut bridge = h.bridge();
    bridge.initialize().await;
    let listing = bridge.request("tools/list", "{}").await;
    let tools = listed_tools(&listing);
    let mut names: Vec<&str> = tools.iter().map(|(name, _)| *name).collect();
    names.sort_unstable();
    assert_eq!(names, TOOLS, "{listing}");
    // A tool's fields, and its schema's, come in key order, so a schema's
    // own type is its last field and the annotations follow it.
    for (name, fields) in tools {
        assert!(fields.starts_with(r#","description":""#), "{name}");
        assert!(!fields.starts_with(r#","description":"""#), "{name}");
        assert!(fields.contains(r#""inputSchema":{"#), "{name}");
        let typed = r#""type":"object"},"annotations":{"readOnlyHint":"#;
        assert!(fields.contains(typed), "{name}");
    }
}

#[test]
fn the_guide_names_every_tool_the_bridge_offers() {
    let guide_path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/mcp.md");
    let guide = std::fs::read_to_string(guide_path).expect("docs/mcp.md");
    let section: Vec<&str> = guide
        .lines()
        .skip_while(|line| *line != "## Tools")
        .skip(1)
        .take_while(|line| !line.starts_with("## "))
        .collect();
    assert!(!section.is_empty(), "docs/mcp.md has no ## Tools section");
    let missing: Vec<&str> = TOOLS
        .into_iter()
        .filter(|name| {
            let row = format!("| `{name}` |");
            !section.iter().any(|line| line.starts_with(&row))
        })
        .collect();
    assert!(missing.is_empty(), "docs/mcp.md has no row for {missing:?}");
}

#[tokio::test]
async fn an_agents_rename_shows_in_a_persons_listing() {
    let h = Harness::new("mcp-rename");
    h.new_detached_session("work", READY_THEN_CAT).await;
    let mut bridge = h.bridge();
    bridge.initialize().await;
    let opening = r#"{"target":"$0","command":["/bin/sh","-c","exec cat"]}"#;
    let opened = bridge.call("new-window", opening).await;
    assert_ok(&opened);
    assert_row(structured(&opened), &[r#""window":"@1""#, r#""pane":"%1""#]);

    let renaming = r#"{"target":"@1","name":"agent-work"}"#;
    let renamed = bridge.call("rename-window", renaming).await;
    assert_ok(&renamed);
    assert!(renamed.contains(DONE), "{renamed}");
    let listing = [
        "list-windows",
        "-t",
        "work",
        "-F",
        "#{window_id} #{window_name}",
    ];
    let windows = h.script_ok(&listing).await;
    assert!(windows.contains("@1 agent-work\n"), "{windows:?}");
}

#[tokio::test]
async fn an_agent_cannot_stop_the_server_by_default() {
    let h = Harness::new("mcp-stop");
    h.new_detached_session("work", READY_THEN_CAT).await;
    let mut bridge = h.bridge();
    bridge.initialize().await;
    assert_tool_error(&bridge.call("kill-server", "{}").await, KILL_SERVER_DENIED);

    assert_eq!(h.script_ok(&["has-session", "-t", "work"]).await, "");
    assert_ok(&bridge.call("list-sessions", "{}").await);
    assert!(h.socket_path().exists(), "the server's socket is gone");
}

#[tokio::test]
async fn an_agent_lays_out_and_swaps_panes_in_its_own_window() {
    let h = Harness::new("mcp-arrange");
    let mut bridge = h.bridge();
    bridge.initialize().await;
    let opened = bridge
        .call("new-session", r#"{"command":["/bin/sh","-c","exec cat"]}"#)
        .await;
    assert_ok(&opened);
    assert_made(&bridge.split(SPLIT_FIRST).await, "%1");
    let second = r#"{"target":"%1","command":["/bin/sh","-c","exec cat"]}"#;
    assert_made(&bridge.split(second).await, "%2");

    let layout = r#"{"target":"@0","layout":"even-vertical"}"#;
    let arranged = bridge.call("select-layout", layout).await;
    assert_ok(&arranged);
    assert!(arranged.contains(DONE), "{arranged}");
    let swapping = r#"{"target":"%0","with":"%2"}"#;
    let swapped = bridge.call("swap-pane", swapping).await;
    assert_ok(&swapped);
    assert!(swapped.contains(DONE), "{swapped}");
    let order = h
        .script_ok(&["list-panes", "-t", "$0", "-F", "#{pane_id}"])
        .await;
    assert_eq!(order, "%2\n%1\n%0\n");

    let rotating = bridge.call("rotate-window", r#"{"target":"@0"}"#).await;
    assert!(rotating.contains(r#""isError":true"#), "{rotating}");
    assert!(rotating.contains("pane.focus denied"), "{rotating}");
}

#[tokio::test]
async fn an_agents_tag_on_its_own_session_shows_in_a_persons_listing() {
    let h = Harness::new("mcp-option");
    h.new_detached_session("work", READY_THEN_CAT).await;
    let mut bridge = h.bridge();
    bridge.initialize().await;
    let opening = r#"{"name":"agents","command":["/bin/sh","-c","exec cat"]}"#;
    assert_ok(&bridge.call("new-session", opening).await);
    let own = r#"{"target":"$1","name":"@ticket","value":"42"}"#;
    let set = bridge.call("set-option", own).await;
    assert_ok(&set);
    assert!(set.contains(DONE), "{set}");
    let theirs = r#"{"target":"$0","name":"@ticket","value":"42"}"#;
    assert_tool_error(&bridge.call("set-option", theirs).await, OPTION_DENIED);
    let tags = ["list-sessions", "-F", "#{session_name} #{@ticket}"];
    assert_eq!(h.script_ok(&tags).await, "agents 42\nwork \n");
}
