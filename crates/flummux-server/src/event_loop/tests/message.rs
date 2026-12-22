use flummux_protocol::{Attrs, Color};

use super::keys::cell_at;
use super::reload::frames;
use super::*;

/// The last row of [`SIZE`].
pub(super) const BOTTOM: u16 = SIZE.rows - 1;
const DISPLAY_TIME: Duration = Duration::from_millis(750);
const JUST_BEFORE: Duration = Duration::from_millis(749);
const REST: Duration = Duration::from_millis(1);

/// A rig where the prefix key `m` shows `text` as a line.
fn showing(text: &str) -> Rig {
    let command = format!("display-message {text}");
    Rig::start_with_lines(key_table(
        "C-b",
        "none",
        10,
        &[(Table::Prefix, "m", &command, false)],
    ))
}

/// The bottom row `update` draws, if it draws any of it: its text, and
/// whether every cell is in reverse video.
pub(super) fn bottom(update: &FrameUpdate) -> Option<(String, bool)> {
    let cells: Vec<_> = (0..SIZE.cols)
        .map(|col| cell_at(update, BOTTOM, col))
        .collect::<Option<_>>()?;
    let reversed = cells.iter().all(|c| c.attrs.contains(Attrs::REVERSE));
    Some((cells.iter().map(|c| c.ch).collect(), reversed))
}

/// The newest frame queued for `rx`, if any.
pub(super) fn latest(rx: &mut OutboxReceiver) -> Option<FrameUpdate> {
    frames(rx).pop()
}

/// Asserts that `update` redraws the bottom row as plain blanks.
fn assert_message_gone(update: &FrameUpdate) {
    let (row, reversed) = bottom(update).expect("the bottom row changed");
    assert!(row.trim().is_empty() && !reversed, "{row:?}");
}

/// Presses the key that shows the message and returns the bottom row it
/// drew, with whether that row is in reverse video.
async fn show(rig: &Rig, rx: &mut OutboxReceiver) -> (String, bool) {
    rig.input(1, b"\x02m").await;
    rig.settle().await;
    let shown = latest(rx).expect("the message was drawn");
    bottom(&shown).expect("the bottom row changed")
}

#[tokio::test]
async fn message_shows_on_bottom_row_until_display_time() {
    let rig = showing("hello");
    let mut rx = rig.create(1).await;
    let (row, reversed) = show(&rig, &mut rx).await;
    assert_eq!(row.trim_end(), "hello");
    assert!(reversed, "the message is in reverse video");

    assert_message_gone(&redrawn_at_display_time(&rig, &mut rx).await);
}

/// Moves `rig`'s clock to just before `display-time` and then to it,
/// sending a deadline each time. Asserts that nothing is redrawn for `rx`
/// at first, and returns the frame drawn at `display-time`.
pub(super) async fn redrawn_at_display_time(rig: &Rig, rx: &mut OutboxReceiver) -> FrameUpdate {
    rig.clock.advance(JUST_BEFORE);
    rig.send(StateMsg::Deadline).await;
    rig.settle().await;
    assert!(latest(rx).is_none(), "not due yet");

    rig.clock.advance(REST);
    rig.send(StateMsg::Deadline).await;
    rig.settle().await;
    latest(rx).expect("redrawn at display-time")
}

#[tokio::test(start_paused = true)]
async fn state_task_wakes_itself_when_the_message_expires() {
    let rig = showing("hello");
    let mut rx = rig.create(1).await;
    rig.input(1, b"\x02m").await;
    rig.settle().await;
    assert!(latest(&mut rx).is_some());
    rig.clock.advance(DISPLAY_TIME);
    tokio::time::advance(DISPLAY_TIME).await;
    assert_message_gone(&frame(&mut rx).await);
}

#[tokio::test]
async fn key_clears_message() {
    let rig = showing("hello");
    let (mut rx, mut pane) = rig.create_with_pane().await;
    rig.input(1, b"\x02m").await;
    rig.settle().await;
    assert!(latest(&mut rx).is_some());
    rig.input(1, b"x").await;
    assert_eq!(next_write(&mut pane).await, b"x");
    rig.settle().await;
    assert_message_gone(&latest(&mut rx).expect("the row was redrawn"));
}

#[tokio::test]
async fn a_bound_message_expands_and_draws_its_styles() {
    let rig = showing("'#[fg=red]#S#[default] x'");
    let mut rx = rig.create(1).await;
    rig.input(1, b"\x02m").await;
    rig.settle().await;
    let shown = latest(&mut rx).expect("the message was drawn");
    let (row, reversed) = bottom(&shown).expect("the bottom row changed");
    assert!(row.starts_with("w x "), "{row:?}");
    assert!(reversed, "the row keeps its reverse video");
    let cell = |col| cell_at(&shown, BOTTOM, col).expect("a drawn cell");
    assert_eq!(cell(0).fg, Color::Indexed(1));
    assert_eq!(cell(2).fg, Color::Default);
    assert!(cell(0).attrs.contains(Attrs::REVERSE));
    assert!(cell(2).attrs.contains(Attrs::REVERSE));
}

#[tokio::test]
async fn a_message_as_wide_as_the_row_fills_it() {
    let full = "w".repeat(usize::from(SIZE.cols));
    let rig = showing(&full);
    let mut rx = rig.create(1).await;
    assert_eq!(show(&rig, &mut rx).await, (full, true));
}

#[tokio::test]
async fn a_message_shown_while_the_client_is_behind_is_in_the_frame_it_takes() {
    let rig = showing("hello");
    let mut rx = rig.connect_real(1, 3).await;
    rig.request(1, new_session(true)).await;
    rig.settle().await;
    latest(&mut rx).expect("the attach frame is waiting");
    rig.output(b"x").await;
    rig.settle().await;
    rig.input(1, b"\x02m").await;
    rig.settle().await;
    let it = latest(&mut rx).expect("a frame is waiting");
    assert!(it.full, "the frames it missed were replaced by a full one");
    assert_eq!(bottom(&it), Some((as_drawn("hello"), true)));
}

/// What a client's queued messages hold: its frames, and whether any
/// `ServerMessage::Error` came with them.
pub(super) fn drained(rx: &mut OutboxReceiver) -> (Vec<FrameUpdate>, bool) {
    let mut frames = Vec::new();
    let mut errored = false;
    while let Ok(msg) = rx.try_recv() {
        match msg {
            ServerMessage::Frame(update) => frames.push(update),
            ServerMessage::Error { .. } => errored = true,
            _ => {}
        }
    }
    (frames, errored)
}

/// Whether `update` draws a message on the bottom row.
pub(super) fn shows_a_message(update: &FrameUpdate) -> bool {
    matches!(bottom(update), Some((_, true)))
}

/// `text` as the bottom row draws it: cut to the width, padded with blanks.
fn as_drawn(text: &str) -> String {
    let cols = usize::from(SIZE.cols);
    format!("{text:<cols$}").chars().take(cols).collect()
}

#[tokio::test]
async fn failed_bindings_show_their_error_only_to_the_client_that_pressed_them() {
    let keys = key_table(
        "C-b",
        "none",
        10,
        &[(Table::Prefix, "h", "if-pane-command zsh last-window", false)],
    );
    let rig = Rig::start_with_lines(keys);
    *rig.foreground.lock().unwrap() = Some("zsh".into());
    let (mut rx1, _pane) = rig.create_with_pane().await;
    let (mut rx2, _) = rig.join(2, attach_session("w", SIZE)).await;
    let cases: [(&[u8], &str); 3] = [
        (b"\x029", "can't find window: 9"),
        (b"\x02;", "no last pane"),
        (b"\x02h", "no last window"),
    ];
    for (keys, text) in cases {
        rig.clock.advance(DISPLAY_TIME);
        rig.send(StateMsg::Deadline).await;
        rig.settle().await;
        drained(&mut rx1);
        drained(&mut rx2);
        rig.input(1, keys).await;
        rig.settle().await;
        let (own, errored) = drained(&mut rx1);
        assert!(!errored, "{text}: no Error is sent");
        let row = own.iter().rev().find_map(bottom).expect(text);
        assert_eq!(row, (as_drawn(text), true), "{text}");
        let (other, _) = drained(&mut rx2);
        assert!(!other.iter().any(shows_a_message), "{text}: leaked");
    }
}

#[tokio::test]
async fn a_binding_that_succeeds_shows_no_message() {
    let rig = Rig::start_with_lines(KeyTable::defaults());
    let (mut rx, _pane) = rig.create_with_pane().await;
    drained(&mut rx);
    rig.input(1, b"\x02c").await;
    rig.settle().await;
    let (shown, errored) = drained(&mut rx);
    assert!(!errored && !shown.iter().any(shows_a_message));
}

#[tokio::test]
async fn a_failed_command_line_shows_no_message() {
    let rig = Rig::start_with_lines(KeyTable::defaults());
    let mut viewer = rig.create(1).await;
    let mut cli = rig.connect(2, OUTBOX).await;
    drained(&mut viewer);
    rig.request(2, command(&["select-window", "-t", "9"], None))
        .await;
    assert_eq!(
        result(&mut cli).await.as_deref(),
        Some("can't find window: 9")
    );
    rig.settle().await;
    let (shown, _) = drained(&mut viewer);
    assert!(!shown.iter().any(shows_a_message));
}
