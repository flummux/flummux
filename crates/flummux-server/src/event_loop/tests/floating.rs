use flummux_protocol::Attrs;

use super::keys::{assert_no_write, cell_at};
use super::message::{BOTTOM, drained, latest, redrawn_at_display_time, shows_a_message};
use super::*;
use crate::settings::MessageSettings;

/// A message too wide for a row of [`SIZE`]: its box is 18 columns wide and
/// 4 rows tall, at column 1 of row 0.
const LONG: &str = "no config file to reload";

/// The prefix key `m` shows [`LONG`].
fn long_message_keys() -> KeyTable {
    let command = format!("display-message {LONG}");
    key_table("C-b", "none", 10, &[(Table::Prefix, "m", &command, false)])
}

/// The `len` characters on the screen from (`row`, `col`) after `update`,
/// over a screen that was blank there.
fn drawn(update: &FrameUpdate, row: u16, col: u16, len: u16) -> String {
    (col..col + len)
        .map(|c| cell_at(update, row, c).map_or(' ', |cell| cell.ch))
        .collect()
}

/// Whether `update` draws a box holding [`LONG`] in the middle of [`SIZE`].
fn draws_the_box(update: &FrameUpdate) -> bool {
    drawn(update, 0, 1, 10) == "╭─ Message"
        && drawn(update, 1, 3, 14) == "no config file"
        && drawn(update, 2, 3, 9) == "to reload"
}

/// Presses the key that shows [`LONG`] as client 1 and returns the newest
/// frame, which draws its box.
async fn show(rig: &Rig, rx: &mut OutboxReceiver) -> FrameUpdate {
    rig.input(1, b"\x02m").await;
    rig.settle().await;
    let shown = latest(rx).expect("the box was drawn");
    assert!(draws_the_box(&shown), "{shown:?}");
    shown
}

#[tokio::test]
async fn a_styled_message_wider_than_the_row_shows_whole_in_the_box() {
    let command = "display-message '#[fg=red]no config #[bold]file#[default] to reload'";
    let keys = key_table("C-b", "none", 10, &[(Table::Prefix, "m", command, false)]);
    let rig = Rig::start_keyed(keys);
    let mut rx = rig.create(1).await;
    show(&rig, &mut rx).await;
}

#[tokio::test]
async fn a_long_message_shows_in_a_box_until_display_time() {
    let rig = Rig::start_keyed(long_message_keys());
    let mut rx = rig.create(1).await;
    let shown = show(&rig, &mut rx).await;
    assert!(!shows_a_message(&shown), "nothing on the message row");

    let gone = redrawn_at_display_time(&rig, &mut rx).await;
    assert_redrawn_blank(&shown, &gone);
}

/// Asserts that every cell `shown` drew that is not blank is drawn blank
/// again by `gone`.
fn assert_redrawn_blank(shown: &FrameUpdate, gone: &FrameUpdate) {
    for run in &shown.runs {
        for (col, cell) in (run.col..).zip(&run.cells) {
            if cell.ch != ' ' {
                let now = cell_at(gone, run.row, col).map(|c| c.ch);
                assert_eq!(now, Some(' '), "({}, {col})", run.row);
            }
        }
    }
}

#[tokio::test]
async fn the_key_that_closes_a_box_never_reaches_the_pane() {
    let rig = Rig::start_configured(ServerConfig {
        keys: long_message_keys(),
        message: MessageSettings {
            lasts: None,
            ..test_config().message
        },
        ..test_config()
    });
    let (mut rx, mut pane) = rig.create_with_pane().await;
    let shown = show(&rig, &mut rx).await;
    rig.input(1, b"x").await;
    rig.settle().await;
    let gone = latest(&mut rx).expect("the box's cells were redrawn");
    assert_redrawn_blank(&shown, &gone);
    assert_no_write(&mut pane);
    rig.input(1, b"y").await;
    assert_eq!(next_write(&mut pane).await, b"y", "x was never written");
}

#[tokio::test]
async fn a_client_shrunk_below_the_box_gets_the_message_on_its_row() {
    let rig = Rig::start_keyed(long_message_keys());
    let mut rx = rig.create(1).await;
    show(&rig, &mut rx).await;
    rig.request(1, ClientMessage::Resize(Size::new(12, SIZE.rows)))
        .await;
    rig.settle().await;
    let shrunk = latest(&mut rx).expect("the shrunk screen was drawn");
    assert_eq!(drawn(&shrunk, BOTTOM, 0, 12), "no config fi");
    let reversed = (0..12)
        .all(|col| cell_at(&shrunk, BOTTOM, col).is_some_and(|c| c.attrs.contains(Attrs::REVERSE)));
    assert!(reversed, "the message row is in reverse video");
}

#[tokio::test]
async fn a_long_error_shows_in_a_box_only_to_the_client_that_pressed_the_key() {
    let keys = key_table(
        "C-b",
        "none",
        10,
        &[(Table::Prefix, "r", "source-file", false)],
    );
    let rig = Rig::start_keyed(keys);
    let (mut rx1, _pane) = rig.create_with_pane().await;
    let (mut rx2, _) = rig.join(2, attach_session("w", SIZE)).await;
    drained(&mut rx1);
    drained(&mut rx2);
    rig.input(1, b"\x02r").await;
    rig.settle().await;
    let (own, errored) = drained(&mut rx1);
    assert!(!errored, "no Error is sent");
    assert!(own.iter().any(draws_the_box), "{own:?}");
    assert!(!own.iter().any(shows_a_message));
    let (other, _) = drained(&mut rx2);
    assert!(!other.iter().any(draws_the_box), "leaked");
}
