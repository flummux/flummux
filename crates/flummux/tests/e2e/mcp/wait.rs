//! `wait-for-output` end to end: a wait ends when its pattern prints, when
//! its pane goes quiet and when its pane closes, a wait on a pane whose
//! program has already exited ends at once, a wait from the cursor
//! `send-keys` returned sees what the keys printed before it began, and a
//! wait the agent host cancels is gone from the server.

use super::{SPLIT_FIRST, assert_made, assert_ok, assert_tool_error, start_session};
use crate::harness::{Bridge, Harness};

/// What the server logs as it starts a wait: the wait is a `pane.read`.
const WAIT_STARTED: [&str; 2] = ["agent command allowed", "kind=pane.read"];
/// A wait on `%1` for text it never prints.
const NEVER: &str = r#"{"target":"%1","pattern":"never-printed","timeout":600}"#;
/// What the bridge logs for each reply nobody waits for any more: a
/// cancelled call's, and its `Cancel`'s.
const ABANDONED: &str = "a reply came for a call that was abandoned";
/// What an agent with the most replies waiting is told for one more.
const FULL: &str = "too many requests waiting for a reply, at most 32 at once: cancel one or \
     wait for one to be answered";
/// The most replies one agent may have waiting.
const MAX_PENDING: usize = 32;

/// Asserts that `response` is a wait's result that ended as `ended`, and
/// returns it.
fn assert_ended<'a>(response: &'a str, ended: &str) -> &'a str {
    assert_ok(response);
    let field = format!(r#""ended":"{ended}""#);
    assert!(response.contains(&field), "{response}");
    response
}

/// Starts a server with one detached session, `%0`, and a bridge that has
/// split it into `%1`, which runs `cat`.
async fn agent_with_a_pane(h: &Harness) -> Bridge {
    start_session(h).await;
    let mut bridge = h.bridge();
    bridge.initialize().await;
    assert_made(&bridge.split(SPLIT_FIRST).await, "%1");
    bridge
}

#[tokio::test]
async fn a_wait_ends_when_its_pattern_prints() {
    let h = Harness::new("mcp-wait-pattern");
    let mut bridge = h.bridge();
    bridge.initialize().await;
    assert_ok(
        &bridge
            .call("new-session", r#"{"command":["/bin/sh"]}"#)
            .await,
    );

    let waiting = r#"{"target":"%0","pattern":"mark-done","timeout":600}"#;
    let wait = bridge.start_call("wait-for-output", waiting).await;
    h.logged(&WAIT_STARTED, 1).await;
    // The echoed command line holds `mark-%s`, never `mark-done`.
    let typing = r#"{"target":"%0","keys":[{"text":"sleep 0.1; printf 'mark-%s\\n' done"},{"key":"Enter"}]}"#;
    assert_ok(&bridge.call("send-keys", typing).await);
    let waited = bridge.response(wait).await;
    assert!(
        assert_ended(&waited, "pattern").contains("mark-done"),
        "{waited}"
    );
}

/// The output cursor in `response`, a `send-keys` or `paste-buffer` result.
fn output_at(response: &str) -> u64 {
    const FIELD: &str = r#""output_at":"#;
    let start = response.find(FIELD).map(|at| at + FIELD.len());
    let digits: String = start
        .map(|start| &response[start..])
        .unwrap_or_default()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits
        .parse()
        .unwrap_or_else(|_| panic!("no output_at in {response}"))
}

#[tokio::test]
async fn a_wait_after_the_keys_sees_what_they_printed_before_it_began() {
    let h = Harness::new("mcp-wait-after");
    let mut bridge = h.bridge();
    bridge.initialize().await;
    assert_ok(
        &bridge
            .call("new-session", r#"{"command":["/bin/sh"]}"#)
            .await,
    );

    // A barrier: once it ends, the command's output has been fed.
    let barrier = r#"{"target":"%0","pattern":"mark-done","timeout":600}"#;
    let wait = bridge.start_call("wait-for-output", barrier).await;
    h.logged(&WAIT_STARTED, 1).await;
    let typing = r#"{"target":"%0","keys":[{"text":"printf 'mark-%s\\n' done"},{"key":"Enter"}]}"#;
    let typed = bridge.call("send-keys", typing).await;
    assert_ok(&typed);
    let cursor = output_at(&typed);
    assert_ended(&bridge.response(wait).await, "pattern");

    let late = format!(r#"{{"target":"%0","pattern":"mark-done","timeout":10,"after":{cursor}}}"#);
    let waited = bridge.call("wait-for-output", &late).await;
    assert!(
        assert_ended(&waited, "pattern").contains("mark-done"),
        "{waited}"
    );
}

#[tokio::test]
async fn a_wait_for_quiet_ends_once_the_pane_is_quiet() {
    let h = Harness::new("mcp-wait-quiet");
    let mut bridge = agent_with_a_pane(&h).await;
    // A timeout well inside the hang guard, so a wait that missed the quiet
    // ends as a timeout rather than hanging the test.
    let waiting = r#"{"target":"%1","quiet":0.2,"timeout":10}"#;
    assert_ended(&bridge.call("wait-for-output", waiting).await, "quiet");
}

#[tokio::test]
async fn a_wait_whose_pane_is_killed_ends_pane_closed() {
    let h = Harness::new("mcp-wait-closed");
    let mut bridge = agent_with_a_pane(&h).await;
    let wait = bridge.start_call("wait-for-output", NEVER).await;
    h.logged(&WAIT_STARTED, 1).await;
    h.script_ok(&["kill-pane", "-t", "%1"]).await;
    assert_ended(&bridge.response(wait).await, "pane-closed");
}

#[tokio::test]
async fn a_wait_on_a_pane_that_already_exited_ends_exit() {
    let h = Harness::new("mcp-wait-dead");
    h.write_default_config("[options]\nremain-on-exit = \"on\"\n");
    start_session(&h).await;
    let mut bridge = h.bridge();
    bridge.initialize().await;
    let exiting = r#"{"target":"%0","command":["/bin/sh","-c","exit 3"]}"#;
    assert_made(&bridge.split(exiting).await, "%1");
    let waiting = r#"{"target":"%1","pattern":"never-printed","timeout":10}"#;
    assert_ended(&bridge.call("wait-for-output", waiting).await, "exit");
    for waiting in [waiting, r#"{"target":"%1","until_exit":true,"timeout":10}"#] {
        assert_ended(&bridge.call("wait-for-output", waiting).await, "exit");
    }
}

#[tokio::test]
async fn a_cancelled_wait_leaves_no_reply_waiting_on_the_server() {
    let h = Harness::new("mcp-wait-cancel");
    start_session(&h).await;
    let mut bridge = h.logging_bridge("flummux_mcp=debug");
    bridge.initialize().await;
    assert_made(&bridge.split(SPLIT_FIRST).await, "%1");

    let cancelled = bridge.start_call("wait-for-output", NEVER).await;
    h.logged(&WAIT_STARTED, 1).await;
    let cancelling = format!(r#"{{"requestId":{cancelled},"reason":"e2e"}}"#);
    bridge.notify("notifications/cancelled", &cancelling).await;
    // The server answers the wait, then the `Cancel`, and the bridge drops
    // both: once it has dropped the second, the server has settled the wait.
    bridge.logged(ABANDONED, 2).await;
    assert_ok(&bridge.call("list-sessions", "{}").await);

    let mut waits = Vec::new();
    for _ in 0..MAX_PENDING {
        waits.push(bridge.start_call("wait-for-output", NEVER).await);
    }
    h.logged(&WAIT_STARTED, 1 + MAX_PENDING).await;
    assert_tool_error(&bridge.call("wait-for-output", NEVER).await, FULL);

    let (status, stderr) = h
        .run_in_pane_env(&["send-keys", "never-printed", "Enter"], Some("%1"))
        .await;
    assert!(status.success(), "{stderr}");
    for wait in waits {
        assert_ended(&bridge.response(wait).await, "pattern");
    }
    assert!(
        !bridge.answered(cancelled),
        "the host was answered for the call it cancelled"
    );
}
