//! `flummux list-agent-activity` end to end: what a person reads of what
//! agents did through real bridges.

use super::{SPLIT_FIRST, assert_made, start_session};
use crate::harness::{Bridge, Harness};

const KILL_DENIED: &str = "agent 0 \"e2e-agent\": pane.kill %0: denied: agents may not close a pane they did not create unless allowed in [agents] allow";
const READ_DENIED: &str = "agent 1 \"e2e-agent\": pane.read %0: denied: agents may not read a pane they did not create unless allowed in [agents] allow (x2)";

/// What `flummux list-agent-activity` prints with `flags`, each line without
/// its time, which must look like `2026-12-29 14:02:11`.
async fn activity(h: &Harness, flags: &[&str]) -> Vec<String> {
    let line = [&["list-agent-activity"], flags].concat();
    let printed = h.script_ok(&line).await;
    printed.lines().map(without_time).collect()
}

/// `line` without the time it starts with; the line about dropped entries
/// has none and is kept whole.
fn without_time(line: &str) -> String {
    if line.starts_with("older entries dropped: ") {
        return line.to_owned();
    }
    let (time, rest) = line.split_at_checked(20).expect("a time and more");
    let shape = time.replace(|ch: char| ch.is_ascii_digit(), "0");
    assert_eq!(shape, "0000-00-00 00:00:00 ", "{line:?}");
    rest.to_owned()
}

/// Has `bridge` ask to do `tool` to `%0`, a person's pane, which it is
/// denied.
async fn denied(bridge: &mut Bridge, tool: &str) {
    let response = bridge.call(tool, r#"{"target":"%0"}"#).await;
    assert!(response.contains(r#""isError":true"#), "{response}");
}

#[tokio::test]
async fn a_person_lists_what_two_agents_did() {
    let h = Harness::new("mcp-activity");
    start_session(&h).await;
    let mut first = h.bridge();
    first.initialize().await;
    assert_made(&first.split(SPLIT_FIRST).await, "%1");
    denied(&mut first, "kill-pane").await;
    let mut second = h.bridge();
    second.initialize().await;
    for _ in 0..2 {
        denied(&mut second, "capture-pane").await;
    }

    let all = [
        "agent 0 \"e2e-agent\": connected",
        "agent 0 \"e2e-agent\": pane.split %0: allowed",
        KILL_DENIED,
        "agent 1 \"e2e-agent\": connected",
        READ_DENIED,
    ];
    assert_eq!(activity(&h, &[]).await, all);
    assert_eq!(activity(&h, &["-a", "1"]).await, all[3..]);
    assert_eq!(activity(&h, &["-d"]).await, [KILL_DENIED, READ_DENIED]);
    assert_eq!(activity(&h, &["-d", "-a", "0"]).await, [KILL_DENIED]);
    assert!(activity(&h, &["-a", "7"]).await.is_empty());

    let out = h.script(&["list-agent-activity", "-a", "x"]).await;
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "flummux: invalid argument \"x\" for list-agent-activity -a: expected an agent's id, such as 3\n"
    );
}

#[tokio::test]
async fn with_no_agent_there_is_nothing_to_list() {
    let h = Harness::new("mcp-activity-none");
    start_session(&h).await;
    assert_eq!(h.script_ok(&["list-agent-activity"]).await, "");
}

#[tokio::test]
async fn the_listing_says_that_older_entries_were_dropped() {
    const DROPPED: &str = "older entries dropped: 2 (all agents)";
    let h = Harness::new("mcp-activity-old");
    start_session(&h).await;
    let mut bridge = h.bridge();
    bridge.initialize().await;
    for tool in ["kill-pane", "capture-pane"].iter().cycle().take(201) {
        denied(&mut bridge, tool).await;
    }
    let lines = activity(&h, &[]).await;
    assert_eq!((lines.len(), lines[0].as_str()), (201, DROPPED));
    assert_eq!(activity(&h, &["-a", "7"]).await, [DROPPED]);
}

#[tokio::test]
async fn a_labels_hidden_characters_are_replaced() {
    let h = Harness::new("mcp-activity-label");
    start_session(&h).await;
    let mut bridge = h.bridge();
    let params = r#"{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"a\u001b[31m\u202eb","version":"1"}}"#;
    bridge.request("initialize", params).await;
    bridge.notify("notifications/initialized", "{}").await;
    denied(&mut bridge, "kill-pane").await;
    let listed = h.script_ok(&["list-agent-activity"]).await;
    let connected = "agent 0 \"a\u{FFFD}[31m\u{FFFD}b\": connected";
    assert!(listed.contains(connected), "{listed:?}");
    assert!(!listed.contains(['\u{1b}', '\u{202e}']), "{listed:?}");
}
