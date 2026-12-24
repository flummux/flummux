//! Boxes an agent puts on a person's screen, end to end: the prompt that
//! asks the person before an action in `[agents] request`, or typing under
//! `input = "confirm"`, and a message.

use std::time::Duration;

use tokio::time::timeout;

use super::{
    SPLIT_FIRST, assert_made, assert_ok, assert_tool_error, attached_session, capture_showing,
    start_session,
};
use crate::harness::{Bridge, GUARD, Harness, Terminal};
use crate::messages::{
    LONG_LASTING, assert_bottom_left_until_a_key, assert_line_until_a_key, attached,
};

/// The keys a prompt names on its bottom edge: it is up once these show. The
/// client moves the cursor after the dot between them, so each is awaited
/// alone.
const PROMPT_KEYS: [&str; 2] = ["y allow once", "n or Esc deny"];
/// How long a prompt ignores keys once it is up: the server's
/// `ANSWER_GUARD`.
const ANSWER_GUARD: Duration = Duration::from_millis(500);
/// How often [`press_until_answered`] presses its key again.
const PRESS_AGAIN: Duration = Duration::from_millis(100);
/// `[agents]` that asks the person before an agent closes a pane.
const REQUEST_KILL: &str = "[agents]\nrequest = [\"pane.kill\"]\n";
/// `[agents]` that asks the person before an agent types into their pane.
const CONFIRM_INPUT: &str = "[agents]\ninput = \"confirm\"\n";
/// Text an agent types into a person's pane: longer than an error quotes,
/// yet shown whole by a prompt.
const TYPED: &str = "agent-typed-0123456789-abcdefghij-klmnop";

/// Reads until `term` shows a prompt holding each of `parts`, then waits
/// out the prompt's answer guard. The client draws a prompt's words apart,
/// leaving the blanks between them as they were, so each part is a word.
///
/// Not a wait for something to happen: the server starts the guard when it
/// puts the prompt up, before the client draws it, so the guard has always
/// passed once its own length has gone by since the test saw the prompt.
async fn prompt_shows(term: &mut Terminal, parts: &[&str]) {
    for part in PROMPT_KEYS.iter().chain(parts) {
        term.read_until(part).await;
    }
    tokio::time::sleep(ANSWER_GUARD).await;
}

/// Presses `key` on `term` until call `id` is answered, and returns the
/// answer.
///
/// For a key that follows a paste: the server never takes an answer from a
/// read that holds a paste, and the client reads what is typed in reads of
/// its own choosing, so a key typed straight after a paste can share its
/// read. A press that does not answer is swallowed.
async fn press_until_answered(
    term: &mut Terminal,
    bridge: &mut Bridge,
    id: u64,
    key: &[u8],
) -> String {
    let answer = bridge.response(id);
    tokio::pin!(answer);
    let pressing = async {
        loop {
            term.write(key).await;
            tokio::select! {
                answer = &mut answer => return answer,
                () = tokio::time::sleep(PRESS_AGAIN) => {}
            }
        }
    };
    timeout(GUARD, pressing)
        .await
        .expect("the prompt is answered in time")
}

/// The panes of the one window, by id.
async fn panes(h: &Harness) -> String {
    h.script_ok(&["list-panes", "-F", "#{pane_id}"]).await
}

/// Starts a server configured with `config`, one session whose pane `%0` a
/// client shows, and a bridge whose split made `%1`.
async fn asked_agent(h: &Harness, config: &str) -> (Terminal, Bridge) {
    h.write_default_config(config);
    let term = attached_session(h).await;
    let mut bridge = h.bridge();
    bridge.initialize().await;
    assert_made(&bridge.split(SPLIT_FIRST).await, "%1");
    (term, bridge)
}

#[tokio::test]
async fn y_at_the_prompt_lets_a_requested_kill_through() {
    let h = Harness::new("mcp-ask-y");
    let (mut term, mut bridge) = asked_agent(&h, REQUEST_KILL).await;
    let kill = bridge.start_call("kill-pane", r#"{"target":"%1"}"#).await;
    prompt_shows(&mut term, &["Confirm", "kill-pane", "%1"]).await;
    term.write(b"y").await;
    assert_ok(&bridge.response(kill).await);
    assert_eq!(panes(&h).await, "%0\n");
}

#[tokio::test]
async fn n_at_the_prompt_denies_a_requested_kill() {
    let h = Harness::new("mcp-ask-n");
    let (mut term, mut bridge) = asked_agent(&h, REQUEST_KILL).await;
    let kill = bridge.start_call("kill-pane", r#"{"target":"%1"}"#).await;
    prompt_shows(&mut term, &["Confirm", "kill-pane", "%1"]).await;
    term.write(b"n").await;
    let refused = "pane.kill denied: the user refused it";
    assert_tool_error(&bridge.response(kill).await, refused);
    assert_eq!(panes(&h).await, "%0\n%1\n");
}

#[tokio::test]
async fn a_requested_kill_with_no_client_attached_is_denied_at_once() {
    let h = Harness::new("mcp-ask-none");
    h.write_default_config(REQUEST_KILL);
    start_session(&h).await;
    let mut bridge = h.bridge();
    bridge.initialize().await;
    assert_made(&bridge.split(SPLIT_FIRST).await, "%1");
    let no_client =
        "pane.kill denied: needs the user's confirmation, and no client is attached to ask";
    assert_tool_error(
        &bridge.call("kill-pane", r#"{"target":"%1"}"#).await,
        no_client,
    );
    assert_eq!(panes(&h).await, "%0\n%1\n");
}

/// `send-keys` arguments that type [`TYPED`] into `%0`.
fn typing_into_p0() -> String {
    format!(r#"{{"target":"%0","keys":[{{"text":"{TYPED}"}}]}}"#)
}

#[tokio::test]
async fn typing_into_a_persons_pane_asks_with_the_whole_text_and_y_types_it() {
    let h = Harness::new("mcp-ask-type");
    let (mut term, mut bridge) = asked_agent(&h, CONFIRM_INPUT).await;
    let typing = bridge.start_call("send-keys", &typing_into_p0()).await;
    let whole = format!("\"{TYPED}\"");
    prompt_shows(&mut term, &["send-keys", "%0", &whole]).await;
    term.write(b"y").await;
    assert_ok(&bridge.response(typing).await);
    capture_showing(&h, "%0", TYPED).await;
}

#[tokio::test]
async fn typing_too_long_to_show_is_denied_without_a_prompt() {
    let h = Harness::new("mcp-ask-long");
    let (_term, mut bridge) = asked_agent(&h, CONFIRM_INPUT).await;
    let long = "x".repeat(1024);
    let typing = format!(r#"{{"target":"%0","keys":[{{"text":"{long}"}}]}}"#);
    let too_long = "pane.input denied: too long to show the user in a prompt";
    assert_tool_error(&bridge.call("send-keys", &typing).await, too_long);
}

#[tokio::test]
async fn a_paste_never_answers_the_prompt_or_reaches_the_pane() {
    const PASTE: &[u8] = b"\x1b[200~y pasted-y\x1b[201~";
    let h = Harness::new("mcp-ask-paste");
    let (mut term, mut bridge) = asked_agent(&h, CONFIRM_INPUT).await;
    let typing = bridge.start_call("send-keys", &typing_into_p0()).await;
    prompt_shows(&mut term, &["send-keys", "%0"]).await;
    term.write(PASTE).await;
    let answer = press_until_answered(&mut term, &mut bridge, typing, b"n").await;
    assert_tool_error(&answer, "pane.input denied: the user refused it");

    // What the person types once the prompt is down reaches the pane after
    // anything the paste could have put there.
    term.write(b"typed-after\r").await;
    let capture = capture_showing(&h, "%0", "typed-after").await;
    assert!(!capture.contains("pasted"), "{capture}");
    assert!(!capture.contains("agent-typed"), "{capture}");
}

#[tokio::test]
async fn source_file_from_an_agent_asks_and_y_reloads() {
    let h = Harness::new("mcp-ask-reload");
    let config = "[agents]\nrequest = [\"config.reload\"]\n";
    let (mut term, mut bridge) = asked_agent(&h, config).await;
    let showing = r#"{"target":"$0","text":"hi"}"#;
    let denied = bridge.call("display-message", showing).await;
    assert!(denied.contains(r#""isError":true"#), "{denied}");

    h.write_default_config(&format!("{config}allow = [\"client.message\"]\n"));
    let reload = bridge.start_call("source-file", "{}").await;
    prompt_shows(&mut term, &["source-file", "config.toml"]).await;
    term.write(b"y").await;
    assert_ok(&bridge.response(reload).await);
    assert_ok(&bridge.call("display-message", showing).await);
}

#[tokio::test]
async fn a_message_shows_in_a_box_that_a_key_closes_on_its_way_to_the_pane() {
    // Rows of `=` under where the box shows, so closing it redraws them.
    const FILLED: &str = "line=$(printf '%079d' 0 | tr 0 =); \
        for i in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do echo \"$line\"; done; \
        printf READY; exec cat";
    let h = Harness::new("mcp-long-message");
    h.write_default_config(
        "[agents]\nallow = [\"client.message\"]\nwarning = false\n[options.message]\ndisplay-time = 0\n",
    );
    h.new_detached_session("work", FILLED).await;
    let mut term = h.run(&["attach"], &[]);
    term.read_until("READY").await;
    let mut bridge = h.bridge();
    bridge.initialize().await;

    let words = "a long note from the agent ".repeat(4);
    let showing = format!(r#"{{"target":"$0","text":"{words}"}}"#);
    assert_ok(&bridge.call("display-message", &showing).await);
    term.read_until("From agent 0 e2e-agent").await;
    term.read_until("any key closes").await;
    term.write(b"Z").await;
    term.read_until_next("==========").await;
    term.write(b"typed-after\r").await;
    let capture = capture_showing(&h, "%0", "typed-after").await;
    assert!(
        capture.lines().any(|line| line == "READYZtyped-after"),
        "{capture}"
    );
}

#[tokio::test]
async fn an_agent_says_how_one_message_is_shown() {
    let h = Harness::new("mcp-message");
    let agents = "[agents]\nallow = [\"client.message\"]\nwarning = false\n";
    let mut term = attached(&h, &format!("{agents}{LONG_LASTING}")).await;
    let mut bridge = h.bridge();
    bridge.initialize().await;
    let boxed =
        r#"{"target":"$0","text":"hi","type":"box","position":"bottom-left","display_time":0}"#;
    assert_ok(&bridge.call("display-message", boxed).await);
    let box_drawn = [
        "╭─ From agent 0 e2e-agent ─╮",
        "│ hi                       │",
        "╰─ any key closes ─────────╯",
    ];
    assert_bottom_left_until_a_key(&mut term, &box_drawn).await;
    let line = r#"{"target":"$0","text":"hi","type":"line"}"#;
    assert_ok(&bridge.call("display-message", line).await);
    assert_line_until_a_key(&mut term, "From agent 0 e2e-agent: hi").await;
}
