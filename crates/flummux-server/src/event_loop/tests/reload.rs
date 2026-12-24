use flummux_protocol::Color;

use super::keys::{assert_no_write, cell_at};

use super::*;
use crate::testing::{PaneRequest, config_from, load_error, loaded_config};

/// A reload result. No reload was requested through a command, so the
/// current request is number 0.
pub(super) fn loaded(result: Result<ServerConfig, LoadError>) -> StateMsg {
    StateMsg::ConfigLoaded {
        seq: 0,
        result: Box::new(result.map(loaded_config)),
    }
}

/// Every message queued for a client so far, frames only.
pub(super) fn frames(rx: &mut OutboxReceiver) -> Vec<FrameUpdate> {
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
    let (mut rx2, _) = rig.join(2, attach_session("w", SIZE)).await;
    frames(&mut rx);
    frames(&mut rx2);
    let config = config_from(
        "[options]\nstatus = \"off\"\nprefix = \"C-a\"\npane-active-border-style = \"fg=blue\"\n",
    );
    rig.send(loaded(Ok(config))).await;
    rig.settle().await;
    let redraw = frames(&mut rx);
    let last = redraw.last().expect("a redraw was sent");
    assert!(last.full, "a reload redraws in full");
    let other = frames(&mut rx2);
    assert!(other.last().is_some_and(|f| f.full), "every client redraws");
    let blue =
        |row| cell_at(last, row, 10).is_some_and(|c| (c.ch, c.fg) == ('│', Color::Indexed(4)));
    assert!((0..SIZE.rows).any(blue), "no blue border");

    rig.input(1, b"\x02c").await;
    assert_eq!(next_write(&mut second).await, b"\x02c");
    rig.input(1, b"\x01c").await;
    assert_eq!(rig.spawns(3).await.len(), 3);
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
    rig.send(loaded(Ok(config))).await;
    rig.input(1, b"c").await;
    assert_eq!(next_write(&mut pane).await, b"c");
    rig.input(2, b"\x1b[1;5A").await;
    assert_eq!(next_write(&mut pane).await, b"\x1b[1;5A");
    assert_eq!(rig.spawned.lock().unwrap().len(), 1, "no window opened");
}

#[tokio::test]
async fn reload_forwards_the_bytes_of_a_half_typed_root_key() {
    let keys = key_table(
        "C-b",
        "none",
        10,
        &[(Table::Root, "M-h", "select-pane -L", false)],
    );
    let rig = Rig::start_keyed(keys);
    let (_rx, mut pane) = rig.create_with_pane().await;
    rig.input(1, b"\x1b[1;").await;
    rig.send(loaded(Ok(config_from("")))).await;
    assert_eq!(next_write(&mut pane).await, b"\x1b[1;");
}

#[tokio::test]
async fn reload_ends_a_repeat_even_when_its_key_stays_bound() {
    const C_LEFT: &[u8] = b"\x1b[1;5D";
    let rig = Rig::start();
    let (_rx, mut first, mut second) = rig.create_split().await;
    let (_rx2, _) = rig.join(2, attach_session("w", SIZE)).await;
    rig.settle().await;
    second.take();
    rig.input(2, b"\x02").await;
    rig.input(2, C_LEFT).await;
    rig.settle().await;
    let moved = second.take();
    assert!(
        matches!(moved[..], [PaneRequest::Resize(_)]),
        "the border moved and nothing was typed: {moved:?}"
    );
    first.take();
    rig.send(loaded(Ok(config_from(
        "[options]\nstatus = \"off\"\npane-border-style = \"fg=red\"\n",
    ))))
    .await;
    rig.input(2, C_LEFT).await;
    rig.settle().await;
    assert_eq!(second.take(), [PaneRequest::Write(C_LEFT.to_vec())]);
    assert_eq!(first.take(), []);
}

#[tokio::test]
async fn failed_reload_keeps_the_running_keys() {
    let rig = Rig::start();
    let (_rx, mut pane) = rig.create_with_pane().await;
    rig.send(loaded(Err(load_error("/c.toml")))).await;
    rig.input(1, b"\x02cz").await;
    let mut second = rig.pane(PaneId(1)).await;
    assert_eq!(next_write(&mut second).await, b"z");
    assert_no_write(&mut pane);
}

#[tokio::test]
async fn host_modes_sent_on_attach_and_reload() {
    let rig = Rig::start_keyed(key_table("C-b", "none", 10, &[]).with_mouse(true));
    let mut rx = rig.connect(1, OUTBOX).await;
    rig.request(1, new_session(true)).await;
    let name = "w".to_owned();
    assert_eq!(recv(&mut rx).await, ServerMessage::Attached { name });
    assert_eq!(recv(&mut rx).await, host_modes(MouseReport::Drag));
    rig.send(loaded(Ok(config_from("[options]\nmouse = false\n"))))
        .await;
    rig.settle().await;
    let seen: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    assert!(seen.contains(&host_modes(MouseReport::Off)), "{seen:?}");
}
