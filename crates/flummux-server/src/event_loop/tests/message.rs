use flummux_protocol::Attrs;

use super::keys::cell_at;
use super::reload::frames;
use super::*;

/// The last row of [`SIZE`].
const BOTTOM: u16 = SIZE.rows - 1;
const DISPLAY_TIME: Duration = Duration::from_millis(750);
const JUST_BEFORE: Duration = Duration::from_millis(749);
const REST: Duration = Duration::from_millis(1);

/// A rig where the prefix key `m` shows `text`.
fn showing(text: &str) -> Rig {
    let command = format!("display-message {text}");
    Rig::start_keyed(key_table(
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
fn latest(rx: &mut mpsc::Receiver<ServerMessage>) -> Option<FrameUpdate> {
    frames(rx).pop()
}

/// Asserts that `update` redraws the bottom row as plain blanks.
fn assert_message_gone(update: &FrameUpdate) {
    let (row, reversed) = bottom(update).expect("the bottom row changed");
    assert!(row.trim().is_empty() && !reversed, "{row:?}");
}

/// Presses the key that shows the message and returns the bottom row it
/// drew, with whether that row is in reverse video.
async fn show(rig: &Rig, rx: &mut mpsc::Receiver<ServerMessage>) -> (String, bool) {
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

    rig.clock.advance(JUST_BEFORE);
    rig.send(StateMsg::Deadline).await;
    rig.settle().await;
    assert!(latest(&mut rx).is_none(), "not due yet");

    rig.clock.advance(REST);
    rig.send(StateMsg::Deadline).await;
    rig.settle().await;
    assert_message_gone(&latest(&mut rx).expect("the row was redrawn"));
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
async fn message_truncated_to_width() {
    let long = "w".repeat(usize::from(SIZE.cols) + 10);
    let rig = showing(&long);
    let mut rx = rig.create(1).await;
    let (row, _) = show(&rig, &mut rx).await;
    assert_eq!(row, "w".repeat(usize::from(SIZE.cols)));
}
