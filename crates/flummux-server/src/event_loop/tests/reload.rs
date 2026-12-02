use flummux_protocol::Color;

use super::keys::{assert_no_write, cell_at};

use super::*;
use crate::testing::config_from;

/// Every message queued for a client so far, frames only.
fn frames(rx: &mut mpsc::Receiver<ServerMessage>) -> Vec<FrameUpdate> {
    std::iter::from_fn(|| rx.try_recv().ok())
        .filter_map(|msg| match msg {
            ServerMessage::Frame(update) => Some(update),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn apply_replaces_keys_and_look() {
    let rig = Rig::start();
    let (mut rx, mut first, mut second) = rig.create_split().await;
    frames(&mut rx);
    let config =
        config_from("[options]\nprefix = \"C-a\"\npane-active-border-style = \"fg=blue\"\n");
    rig.send(StateMsg::ConfigLoaded(Ok(config))).await;
    rig.settle().await;
    let redraw = frames(&mut rx);
    let last = redraw.last().expect("a redraw was sent");
    assert!(last.full, "a reload redraws in full");
    let blue =
        |row| cell_at(last, row, 10).is_some_and(|c| (c.ch, c.fg) == ('│', Color::Indexed(4)));
    assert!((0..SIZE.rows).any(blue), "no blue border");

    rig.input(1, b"\x02c").await;
    assert_eq!(next_write(&mut second).await, b"\x02c");
    rig.input(1, b"\x01c").await;
    rig.settle().await;
    assert_eq!(rig.spawned.lock().unwrap().len(), 3);
    assert_no_write(&mut first);
}

#[tokio::test]
async fn reload_resets_pending_prefix_and_repeat() {
    let rig = Rig::start();
    let (_rx1, mut pane) = rig.create_with_pane().await;
    let (_rx2, _) = rig.join(2, attach_session("w", SIZE)).await;
    rig.input(1, b"\x02").await;
    rig.input(2, b"\x02\x1b[1;5A").await;
    let config = config_from("[actions.resize-pane]\nup = []\n");
    rig.send(StateMsg::ConfigLoaded(Ok(config))).await;
    rig.input(1, b"c").await;
    assert_eq!(next_write(&mut pane).await, b"c");
    rig.input(2, b"\x1b[1;5A").await;
    assert_eq!(next_write(&mut pane).await, b"\x1b[1;5A");
    assert_eq!(rig.spawned.lock().unwrap().len(), 1, "no window opened");
}

#[tokio::test]
async fn failed_reload_keeps_the_running_keys() {
    let rig = Rig::start();
    let (_rx, mut pane) = rig.create_with_pane().await;
    rig.send(StateMsg::ConfigLoaded(Err("/c.toml: bad".into())))
        .await;
    rig.input(1, b"\x02cz").await;
    rig.settle().await;
    let mut second = rig.pane(PaneId(1));
    assert_eq!(next_write(&mut second).await, b"z");
    assert_no_write(&mut pane);
}
