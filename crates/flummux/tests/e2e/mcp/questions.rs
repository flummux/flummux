//! `prompt-user`, `await-prompt` and `withdraw-prompt` end to end: what the
//! person's keys answer, how a question ends without an answer or outlives the
//! call that asked it, who the box says asks, and that no log holds what was
//! asked or answered.

use tokio::time::timeout;

use super::{assert_ok, assert_tool_error, start_session};
use crate::harness::{Bridge, GUARD, Harness, NEW_DETACHED, READY_THEN_CAT, Terminal};

/// A config whose agents may ask, with the mouse on for [`listens`].
const MAY_ASK: &str =
    "[options]\nmouse = true\n[agents]\nallow = [\"client.prompt\"]\nwarning = false\n";
/// A question with options, of which several may be chosen, and a text row.
const QUESTION: &str = r#"{"id":"q1","text":"Which colours?","options":[{"label":"red"},{"label":"green"},{"label":"blue"}],"multiple":true,"allow_text":true}"#;
/// What waits a minute for [`QUESTION`].
const AWAIT: &str = r#"{"id":"q1","wait":60}"#;
/// What [`AWAIT`] gets without that question, as JSON text.
const UNKNOWN: &str = r#"no question \"q1\" to wait for: it was never asked on this connection, was withdrawn, or its result was already given or dropped"#;
/// What a call returns whose question is still open.
const PENDING: &str = r#"{"result":"pending"}"#;
/// What the text row says while it is not highlighted.
const TEXT_ROW: &str = "> move here to type an answer";
/// What the title of an agent's question ends in.
const ASKS: &str = " asks ─";

/// Whether one of `rows` holds `text`.
fn shows(rows: &[String], text: &str) -> bool {
    rows.iter().any(|row| row.contains(text))
}

/// The person's terminal and an agent that may ask them.
async fn person_and_agent(h: &Harness) -> (Terminal, Bridge) {
    h.write_default_config(MAY_ASK);
    let term = super::attached_session(h).await;
    let mut bridge = h.bridge();
    bridge.initialize().await;
    (term, bridge)
}

/// Asks [`QUESTION`], waits until `term` shows it and returns the call's id.
async fn ask(bridge: &mut Bridge, term: &mut Terminal) -> u64 {
    ask_with(bridge, term, QUESTION).await
}

/// Asks [`QUESTION`] in a call that waits a second, and lets that pass.
async fn ask_and_leave(bridge: &mut Bridge, term: &mut Terminal) {
    let waiting = QUESTION.replacen('{', r#"{"wait":1,"#, 1);
    let asking = ask_with(bridge, term, &waiting).await;
    assert_result(&bridge.response(asking).await, PENDING);
}

/// Asks with `arguments`, those of [`QUESTION`] and more, as [`ask`] does.
async fn ask_with(bridge: &mut Bridge, term: &mut Terminal, arguments: &str) -> u64 {
    let asking = bridge.start_call("prompt-user", arguments).await;
    term.read_until_screen(|rows| shows(rows, "Which colours?") && shows(rows, TEXT_ROW))
        .await;
    asking
}

/// Clicks the text row until the question highlights it: it does nothing
/// until the person has paused, a pause the mouse never delays, so from then
/// on it takes their keys.
async fn listens(h: &Harness, term: &mut Terminal) {
    let clicking = async {
        loop {
            if let Some((col, row)) = text_row(&term.screen()) {
                let click = format!("\x1b[<0;{col};{row}M\x1b[<0;{col};{row}m");
                term.write(click.as_bytes()).await;
            }
            tokio::select! {
                () = term.read_until_screen(|rows| shows(rows, ASKS) && !shows(rows, TEXT_ROW)) => {
                    return;
                }
                _ = h.script_ok(&["list-sessions"]) => {}
            }
        }
    };
    timeout(GUARD, clicking)
        .await
        .expect("the question takes a click in time");
}

/// The column and row, from 1, of the text row on a screen of `rows`.
fn text_row(rows: &[String]) -> Option<(usize, usize)> {
    let at = |row: &String| row.find(TEXT_ROW).map(|at| row[..at].chars().count());
    let (row, col) = (1..).zip(rows).find_map(|(n, row)| Some((n, at(row)?)))?;
    Some((col + 1, row))
}

/// Withdraws [`QUESTION`], which call `waiting` waits for, and asserts that
/// this ends the call and takes the question off `term`.
async fn withdraw_from(bridge: &mut Bridge, term: &mut Terminal, waiting: u64) {
    let withdrawn = bridge.call("withdraw-prompt", r#"{"id":"q1"}"#).await;
    assert_result(&withdrawn, "{}");
    assert_unanswered(&bridge.response(waiting).await, "withdrawn");
    term.read_until_screen(|rows| !shows(rows, ASKS)).await;
}

/// Makes two calls that wait for [`QUESTION`], asserts that one is refused
/// because the other waits, and returns the other's id. Calls can overtake each
/// other in the bridge, so the refusal is what shows that a call waits.
async fn await_twice(bridge: &mut Bridge) -> u64 {
    let first = bridge.start_call("await-prompt", AWAIT).await;
    let second = bridge.start_call("await-prompt", AWAIT).await;
    let refusal = async {
        while !bridge.answered(first) && !bridge.answered(second) {
            assert_ok(&bridge.call("list-sessions", "{}").await);
        }
    };
    timeout(GUARD, refusal)
        .await
        .expect("one of two calls is refused");
    let (refused, waiting) = if bridge.answered(first) {
        (first, second)
    } else {
        (second, first)
    };
    let why = r#"another call already waits for question \"q1\""#;
    assert_tool_error(&bridge.response(refused).await, why);
    waiting
}

/// Asserts that `response` is a tool result of `result`, a JSON object, both
/// as structured content and as text.
fn assert_result(response: &str, result: &str) {
    assert_ok(response);
    let structured = format!(r#""structuredContent":{result}"#);
    assert!(response.contains(&structured), "{response}");
    let text = format!(r#""text":"{}""#, result.replace('"', r#"\""#));
    assert!(response.contains(&text), "{response}");
}

/// Asserts that `response` says the question ended without an answer because
/// of `reason`.
fn assert_unanswered(response: &str, reason: &str) {
    let result = format!(r#"{{"reason":"{reason}","result":"unanswered"}}"#);
    assert_result(response, &result);
}

/// Answers the question on `term` with its first and last options and the
/// text `typed`, and sends that from its summary.
async fn answer(h: &Harness, term: &mut Terminal, typed: &str) {
    listens(h, term).await;
    term.write(typed.as_bytes()).await;
    term.write(b"\x1b[A 1").await;
    let row = format!("> {typed}");
    term.read_until_screen(|rows| {
        shows(rows, &row) && shows(rows, "1. [x] red") && shows(rows, "3. [x] blue")
    })
    .await;
    term.write(b"\r").await;
    term.read_until_screen(|rows| shows(rows, "Your answer:") && shows(rows, &row))
        .await;
    outlast_the_pause(h, term).await;
    term.write(b"\r").await;
}

/// Has the server show a message that stays longer than the pause of the box
/// on `term`, and waits until it has gone.
async fn outlast_the_pause(h: &Harness, term: &mut Terminal) {
    let message = ["display-message", "-T", "line", "-d", "600", "pausing"];
    h.script_ok(&message).await;
    term.read_until_screen(|rows| shows(rows, "pausing")).await;
    term.read_until_screen(|rows| !shows(rows, "pausing")).await;
}

#[tokio::test]
async fn the_person_answers_with_options_and_text() {
    let h = Harness::new("mcp-q-answer");
    let (mut term, mut bridge) = person_and_agent(&h).await;
    let asking = ask(&mut bridge, &mut term).await;
    answer(&h, &mut term, "or teal").await;
    let answered = bridge.response(asking).await;
    let result = r#"{"chosen":[0,2],"result":"answered","text":"or teal"}"#;
    assert_result(&answered, result);
    term.read_until_screen(|rows| !shows(rows, ASKS)).await;
}

#[tokio::test]
async fn the_person_dismisses_a_question() {
    let h = Harness::new("mcp-q-dismiss");
    let (mut term, mut bridge) = person_and_agent(&h).await;
    let asking = ask(&mut bridge, &mut term).await;
    listens(&h, &mut term).await;
    term.write(b"\x07").await;
    assert_unanswered(&bridge.response(asking).await, "dismissed");
}

#[tokio::test]
async fn by_default_an_agent_may_not_ask() {
    let h = Harness::new("mcp-q-denied");
    let _term = super::attached_session(&h).await;
    let mut bridge = h.bridge();
    bridge.initialize().await;
    let denied = "client.prompt denied: agents may not ask a person questions unless allowed in [agents] allow";
    assert_tool_error(&bridge.call("prompt-user", QUESTION).await, denied);
    let withdrawn = bridge.call("withdraw-prompt", r#"{"id":"q1"}"#).await;
    assert_result(&withdrawn, "{}");
}

#[tokio::test]
async fn a_question_with_nobody_attached_says_so() {
    let h = Harness::new("mcp-q-none");
    h.write_default_config(MAY_ASK);
    start_session(&h).await;
    let mut bridge = h.bridge();
    bridge.initialize().await;
    let asked = bridge.call("prompt-user", QUESTION).await;
    assert_unanswered(&asked, "no-client");
}

#[tokio::test]
async fn a_call_that_breaks_a_rule_is_a_tool_error_wherever_it_is_found() {
    let h = Harness::new("mcp-q-invalid");
    h.write_default_config(MAY_ASK);
    let mut bridge = h.bridge();
    bridge.initialize().await;
    for (arguments, why) in [
        (
            r#"{"id":"q","text":"t","multiple":true}"#,
            "multiple needs options",
        ),
        (
            r#"{"id":"","text":"t"}"#,
            "id must be 1 to 64 bytes with no hidden characters",
        ),
    ] {
        assert_tool_error(&bridge.call("prompt-user", arguments).await, why);
    }
}

#[tokio::test]
async fn an_agent_withdraws_a_question_while_its_call_waits() {
    let h = Harness::new("mcp-q-withdraw");
    let (mut term, mut bridge) = person_and_agent(&h).await;
    let asking = ask(&mut bridge, &mut term).await;
    withdraw_from(&mut bridge, &mut term, asking).await;
}

#[tokio::test]
async fn a_question_left_pending_is_answered_through_await_prompt() {
    let h = Harness::new("mcp-q-await");
    let (mut term, mut bridge) = person_and_agent(&h).await;
    ask_and_leave(&mut bridge, &mut term).await;
    let again = bridge.call("await-prompt", r#"{"id":"q1","wait":1}"#).await;
    assert_result(&again, PENDING);
    let awaiting = bridge.start_call("await-prompt", AWAIT).await;
    answer(&h, &mut term, "or teal").await;
    let result = r#"{"chosen":[0,2],"result":"answered","text":"or teal"}"#;
    assert_result(&bridge.response(awaiting).await, result);
    let given = bridge.call("await-prompt", AWAIT).await;
    assert_tool_error(&given, UNKNOWN);
}

#[tokio::test]
async fn an_answer_between_two_calls_reaches_the_next() {
    let h = Harness::new("mcp-q-between");
    let (mut term, mut bridge) = person_and_agent(&h).await;
    ask_and_leave(&mut bridge, &mut term).await;
    answer(&h, &mut term, "teal").await;
    term.read_until_screen(|rows| !shows(rows, ASKS)).await;
    let result = r#"{"chosen":[0,2],"result":"answered","text":"teal"}"#;
    assert_result(&bridge.call("await-prompt", AWAIT).await, result);
}

#[tokio::test]
async fn a_question_is_withdrawn_while_awaited() {
    let h = Harness::new("mcp-q-await-withdraw");
    let (mut term, mut bridge) = person_and_agent(&h).await;
    ask_and_leave(&mut bridge, &mut term).await;
    let waiting = await_twice(&mut bridge).await;
    withdraw_from(&mut bridge, &mut term, waiting).await;
}

#[tokio::test]
async fn awaiting_an_unknown_question_is_an_error() {
    let h = Harness::new("mcp-q-await-unknown");
    let _term = super::attached_session(&h).await;
    let mut bridge = h.bridge();
    bridge.initialize().await;
    assert_tool_error(&bridge.call("await-prompt", AWAIT).await, UNKNOWN);
}

#[tokio::test]
async fn cancelling_the_call_takes_the_question_down() {
    let h = Harness::new("mcp-q-cancel");
    let (mut term, mut bridge) = person_and_agent(&h).await;
    let asking = ask(&mut bridge, &mut term).await;
    let cancelling = format!(r#"{{"requestId":{asking},"reason":"e2e"}}"#);
    bridge.notify("notifications/cancelled", &cancelling).await;
    term.read_until_screen(|rows| !shows(rows, ASKS)).await;
    h.logged(&["question ended", "id=q1", "how=request cancelled"], 1)
        .await;
    assert_ok(&bridge.call("list-sessions", "{}").await);
    assert!(!bridge.answered(asking), "the cancelled call was answered");
}

#[tokio::test]
async fn an_agent_in_view_is_told_to_ask_in_its_own_session() {
    let h = Harness::new("mcp-q-visible");
    h.write_default_config(MAY_ASK);
    let mut term = super::attached_session(&h).await;
    let mut bridge = h.bridge_in_pane("%0");
    bridge.initialize().await;
    let told = r#"{"message":"The person can see your pane: ask the question there, in your own session.","reason":"pane-visible","result":"unanswered"}"#;
    assert_result(&bridge.call("prompt-user", QUESTION).await, told);
    h.script_ok(&["new-window"]).await;
    ask(&mut bridge, &mut term).await;
}

#[tokio::test]
async fn the_box_says_which_agent_asks_and_from_which_pane() {
    let h = Harness::new("mcp-q-title");
    let counting = "default-command = \"printf 'second-%s' pane; exec cat\"\n\
        base-index = 1\npane-base-index = 1";
    let config = MAY_ASK.replace("mouse = true", counting);
    h.write_default_config(&config);
    h.new_detached_session("work", READY_THEN_CAT).await;
    let (status, stderr) = h.run_in_pane_env(&["split-window"], Some("%0")).await;
    assert!(status.success(), "{stderr}");
    h.script_ok(&["new-window"]).await;
    let mut term = h.run(&["attach"], &[]);
    term.read_until("second-pane").await;
    let mut bridge = h.bridge_in_pane("%1");
    bridge.initialize().await;
    bridge.start_call("prompt-user", QUESTION).await;
    let title = "╭─ agent 0 e2e-agent in work:1.2 asks ─";
    term.read_until_screen(|rows| shows(rows, title)).await;
}

#[tokio::test]
async fn no_log_holds_what_was_asked_or_answered() {
    const EVERYTHING: (&str, &str) = ("FLUMMUX_LOG", "trace");
    let h = Harness::new("mcp-q-logs");
    h.write_default_config(MAY_ASK);
    let (status, stderr) = h.run_to_end_with(NEW_DETACHED, &[EVERYTHING]).await;
    assert!(status.success(), "{stderr}");
    let mut term = h.run(&["attach"], &[EVERYTHING]);
    term.read_until("READY").await;
    let mut bridge = h.logging_bridge(EVERYTHING.1);
    bridge.initialize().await;
    ask_and_leave(&mut bridge, &mut term).await;
    answer(&h, &mut term, "teal").await;
    let answered = bridge.call("await-prompt", AWAIT).await;
    assert!(answered.contains("teal"), "{answered}");
    bridge.close_input();
    let (_, _, bridge_log) = bridge.finish().await;
    let server_log = h.server_log();
    assert!(
        bridge_log.contains("registered as an agent"),
        "{bridge_log}"
    );
    assert!(server_log.contains("question ended"), "{server_log}");
    for log in [bridge_log, server_log] {
        for private in ["Which colours?", "green", "teal"] {
            assert!(!log.contains(private), "{private:?} is in {log}");
        }
    }
}
