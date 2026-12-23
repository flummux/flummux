//! Messages on an attached client's screen: where `display-message` shows
//! one, how its flags change that, and what a key typed meanwhile does.

use crate::harness::{Harness, READY_THEN_CAT, Terminal};

/// `[options.message]` that keeps a message up for longer than any test runs.
pub(crate) const LONG_LASTING: &str = "[options.message]\ndisplay-time = 60000\n";

/// Starts a server configured with `config` and a client attached to its one
/// session, whose pane echoes what is typed.
pub(crate) async fn attached(h: &Harness, config: &str) -> Terminal {
    h.write_default_config(config);
    h.new_detached_session("work", READY_THEN_CAT).await;
    let mut term = h.run(&["attach"], &[]);
    term.read_until("READY").await;
    term
}

/// Waits until a message is at the bottom left of `term`, just above the
/// status bar, in a box drawn as `rows_drawn`, then checks that `x` closes
/// it and reaches the pane: a message without a time limit.
pub(crate) async fn assert_bottom_left_until_a_key(term: &mut Terminal, rows_drawn: &[&str; 3]) {
    term.read_until_screen(|rows| rows[20..23] == *rows_drawn)
        .await;
    term.write(b"x").await;
    term.read_until_screen(|rows| rows[0] == "READYx" && rows[20..23] == [""; 3])
        .await;
}

/// Waits until the message `line` is alone on the bottom row of `term`, with
/// no box, then checks that `y` takes it down, whatever its time, and
/// reaches the pane.
pub(crate) async fn assert_line_until_a_key(term: &mut Terminal, line: &str) {
    let boxed = |rows: &[String]| rows.iter().any(|row| row.contains('╭'));
    term.read_until_screen(|rows| rows[23] == line && !boxed(rows))
        .await;
    term.write(b"y").await;
    term.read_until_screen(|rows| rows[0] == "READYxy" && rows[23].starts_with("[work]"))
        .await;
}

#[tokio::test]
async fn typing_reaches_the_shell_under_a_message_box_at_the_top_right() {
    let h = Harness::new("mb");
    let mut term = attached(&h, LONG_LASTING).await;
    h.script_ok(&["display-message", "hi"]).await;
    let shows = |typed: &str| {
        let boxed = [
            format!("{typed:67}╭─ Message ─╮"),
            format!("{:67}│ hi        │", ""),
            format!("{:67}╰───────────╯", ""),
        ];
        move |rows: &[String]| rows[..3] == boxed
    };
    term.read_until_screen(shows("READY")).await;
    term.write(b"x").await;
    term.read_until_screen(shows("READYx")).await;
}

#[tokio::test]
async fn flags_say_how_one_message_is_shown() {
    let h = Harness::new("mf");
    let mut term = attached(&h, LONG_LASTING).await;
    let until_a_key = ["display-message", "-P", "bottom-left", "-d", "0", "hi"];
    h.script_ok(&until_a_key).await;
    let box_drawn = [
        "╭─ Message ────────╮",
        "│ hi               │",
        "╰─ any key closes ─╯",
    ];
    assert_bottom_left_until_a_key(&mut term, &box_drawn).await;
    h.script_ok(&["display-message", "-T", "line", "hi"]).await;
    assert_line_until_a_key(&mut term, "hi").await;
}

#[tokio::test]
async fn two_messages_share_the_top_right() {
    let h = Harness::new("feed");
    let mut term = attached(&h, LONG_LASTING).await;
    for text in ["old", "new"] {
        h.script_ok(&["display-message", text]).await;
    }
    term.read_until_screen(|rows| rows[1].contains("│ new ") && rows[4].contains("│ old "))
        .await;
}
