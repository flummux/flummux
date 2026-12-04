use super::*;
use flummux_protocol::Cell;

use crate::clock::Clock;
use crate::testing::fake_state;

/// Sends `input` as client 1 and checks the client is detached by request.
async fn assert_input_detaches(rig: &Rig, rx: &mut mpsc::Receiver<ServerMessage>, input: &[u8]) {
    rig.request(1, ClientMessage::Input(input.to_vec())).await;
    let reason = DetachReason::Requested;
    assert_eq!(recv(rx).await, ServerMessage::Detached { reason });
}

#[tokio::test]
async fn prefix_d_from_client_detaches_it() {
    let rig = Rig::start();
    let mut rx = rig.create(1).await;
    assert_input_detaches(&rig, &mut rx, b"\x02d").await;
}

/// The cell `update` draws at `row`, `col`, if it draws one.
pub(super) fn cell_at(update: &FrameUpdate, row: u16, col: u16) -> Option<&Cell> {
    update.runs.iter().find_map(|run| {
        let first = col.checked_sub(run.col)?;
        run.cells.get(usize::from(first)).filter(|_| run.row == row)
    })
}

/// Whether `update` draws `ch` at `row`, `col`.
fn draws(update: &FrameUpdate, row: u16, col: u16, ch: char) -> bool {
    cell_at(update, row, col).is_some_and(|cell| cell.ch == ch)
}

/// Asserts that nothing has been written to `pane` so far.
pub(super) fn assert_no_write(pane: &mut mpsc::Receiver<PaneRequest>) {
    while let Ok(request) = pane.try_recv() {
        assert!(matches!(request, PaneRequest::Resize(_)), "{request:?}");
    }
}

#[tokio::test]
async fn prefix_percent_splits_the_active_pane() {
    let rig = Rig::start();
    let (mut rx, mut first) = rig.create_with_pane().await;
    rig.input(1, b"\x02%").await;
    loop {
        let update = frame(&mut rx).await;
        if draws(&update, 0, 10, '│') {
            break;
        }
    }
    let spawned = rig.spawned.lock().unwrap().clone();
    assert_eq!(spawned.len(), 2);
    assert_eq!(spawned[1].0, PaneId(1));
    assert_eq!(spawned[1].2, Size { cols: 9, rows: 5 });
    assert_no_write(&mut first);
}

#[tokio::test]
async fn prefix_c_opens_a_window_that_receives_typing() {
    let rig = Rig::start();
    let (mut rx, mut first) = rig.create_with_pane().await;
    rig.output(b"old").await;
    rig.settle().await;
    rig.input(1, b"\x02cnew").await;
    rig.settle().await;
    let spawned = rig.spawned.lock().unwrap().clone();
    assert_eq!(spawned.len(), 2);
    assert_eq!(spawned[1].0, PaneId(1));
    assert_eq!(spawned[1].2, SIZE);
    let mut second = rig.pane(PaneId(1));
    assert_eq!(next_write(&mut second).await, b"new");
    assert_no_write(&mut first);
    let mut shown = String::new();
    while let Ok(ServerMessage::Frame(update)) = rx.try_recv() {
        shown = update.runs.iter().map(text).collect();
    }
    assert_ne!(shown, "", "a frame was sent");
    assert!(!shown.contains("old"), "the new window is shown: {shown:?}");
}

#[tokio::test]
async fn unbound_prefix_key_is_swallowed() {
    let rig = Rig::start();
    let (_rx, mut pane) = rig.create_with_pane().await;
    rig.input(1, b"\x02x").await;
    rig.input(1, b"y").await;
    assert_eq!(next_write(&mut pane).await, b"y");
}

#[tokio::test]
async fn typing_goes_to_the_newly_focused_pane() {
    let rig = Rig::start();
    let (_rx, mut first) = rig.create_with_pane().await;
    rig.input(1, b"\x02%ab").await;
    rig.settle().await;
    let mut second = rig.pane(PaneId(1));
    assert_eq!(next_write(&mut second).await, b"ab");
    assert_no_write(&mut first);
    rig.input(1, b"\x02;c").await;
    assert_eq!(next_write(&mut first).await, b"c");
    assert_no_write(&mut second);
}

#[tokio::test]
async fn detach_works_when_the_pane_queue_is_full() {
    let rig = Rig::start();
    let mut rx = rig.create(1).await;
    // The fake pane's queue holds 16 requests and nothing drains it.
    for _ in 0..16 {
        rig.request(1, ClientMessage::Input(b"x".to_vec())).await;
    }
    assert_input_detaches(&rig, &mut rx, b"x\x02d").await;
}

/// A key table with `prefix` and `prefix2` and the default bindings, plus
/// `[bindings]` entries from the user.
fn keyed(prefix: &str, prefix2: &str, extra: &[(&str, &str)]) -> KeyTable {
    let extra: Vec<_> = extra
        .iter()
        .map(|&(k, c)| (Table::Prefix, k, c, false))
        .collect();
    key_table(prefix, prefix2, 10, &extra)
}

#[tokio::test]
async fn prefix_twice_sends_prefix() {
    let rig = Rig::start();
    let (_rx, mut pane) = rig.create_with_pane().await;
    rig.input(1, b"\x02\x02").await;
    assert_eq!(next_write(&mut pane).await, b"\x02");
}

#[tokio::test]
async fn prefix2_also_works() {
    let rig = Rig::start_keyed(keyed("C-b", "C-a", &[]));
    let (_rx, mut first) = rig.create_with_pane().await;
    rig.input(1, b"\x01cz").await;
    rig.settle().await;
    let mut second = rig.pane(PaneId(1));
    assert_eq!(next_write(&mut second).await, b"z");
    assert_no_write(&mut first);
    rig.input(1, b"\x01\x02").await;
    assert_eq!(next_write(&mut second).await, b"\x02");
}

#[tokio::test]
async fn send_prefix_2_sends_prefix2_to_the_pane() {
    let keys = keyed("C-b", "C-w", &[("C-w", "send-prefix -2")]);
    let rig = Rig::start_keyed(keys);
    let (_rx, mut pane) = rig.create_with_pane().await;
    rig.input(1, b"\x02\x17").await;
    assert_eq!(next_write(&mut pane).await, b"\x17");
    rig.input(1, b"\x17\x17").await;
    assert_eq!(next_write(&mut pane).await, b"\x17");
}

#[tokio::test]
async fn prefix_key_can_be_rebound() {
    let keys = keyed("C-a", "none", &[("C-a", "last-window")]);
    let rig = Rig::start_keyed(keys);
    let (_rx, mut first) = rig.create_with_pane().await;
    rig.input(1, b"\x01c\x01\x01x").await;
    rig.settle().await;
    let mut second = rig.pane(PaneId(1));
    assert_eq!(next_write(&mut first).await, b"x");
    assert_no_write(&mut first);
    assert_no_write(&mut second);
}

#[tokio::test]
async fn root_binding_runs_without_the_prefix_and_other_input_passes() {
    let keys = key_table(
        "C-b",
        "none",
        10,
        &[(Table::Root, "C-\\", "split-window -h", false)],
    );
    let rig = Rig::start_keyed(keys);
    let (_rx, mut first) = rig.create_with_pane().await;
    rig.input(1, b"a\x1b[Ab").await;
    assert_eq!(next_write(&mut first).await, b"a\x1b[Ab");
    rig.input(1, b"\x1c").await;
    rig.settle().await;
    assert_eq!(rig.spawned.lock().unwrap().len(), 2);
    assert_no_write(&mut first);
}

/// Drains `pane` and counts the resizes it was asked for.
fn resizes(pane: &mut mpsc::Receiver<PaneRequest>) -> usize {
    std::iter::from_fn(|| pane.try_recv().ok())
        .filter(|request| matches!(request, PaneRequest::Resize(_)))
        .count()
}

#[tokio::test]
async fn repeatable_key_needs_no_prefix_within_repeat_time() {
    let rig = Rig::start();
    let _rx = rig.create(1).await;
    rig.input(1, b"\x02\"").await;
    rig.settle().await;
    let mut split = rig.pane(PaneId(1));
    resizes(&mut split);
    rig.input(1, b"\x02\x1b[1;5A").await;
    rig.settle().await;
    rig.clock.advance(Duration::from_millis(100));
    rig.input(1, b"\x1b[1;5B").await;
    rig.settle().await;
    assert_eq!(resizes(&mut split), 2);
    rig.clock.advance(Duration::from_millis(501));
    rig.input(1, b"\x1b[1;5B").await;
    rig.settle().await;
    assert_eq!(resizes(&mut split), 0);
}

fn attach_client(state: &mut State) -> (ClientId, mpsc::Receiver<ServerMessage>) {
    let (tx, rx) = mpsc::channel(OUTBOX);
    let client = ClientId(1);
    state.handle(StateMsg::ClientConnected { client, tx });
    let msg = new_session(true);
    state.handle(StateMsg::ClientRequest { client, msg });
    (client, rx)
}

#[test]
fn deadline_message_expires_escape() {
    let keys = keyed("C-b", "none", &[("Escape", "new-window")]);
    let config = ServerConfig {
        keys,
        ..test_config()
    };
    let (mut state, spawned, _receivers, clock) = fake_state(config, 16);
    let (client, mut rx) = attach_client(&mut state);
    assert_eq!(state.next_deadline(), None);
    let msg = ClientMessage::Input(b"\x02\x1b".to_vec());
    state.handle(StateMsg::ClientRequest { client, msg });
    assert_eq!(
        state.next_deadline(),
        Some(clock.now() + Duration::from_millis(10))
    );
    state.handle(StateMsg::Deadline);
    assert_eq!(spawned.lock().unwrap().len(), 1, "not due yet");
    clock.advance(Duration::from_millis(10));
    state.handle(StateMsg::Deadline);
    assert_eq!(spawned.lock().unwrap().len(), 2, "Escape ran new-window");
    assert_eq!(state.next_deadline(), None);
    while let Ok(msg) = rx.try_recv() {
        assert!(!matches!(msg, ServerMessage::Error { .. }), "{msg:?}");
    }
}

#[test]
fn deadline_releases_a_held_update() {
    let (mut state, _spawned, _receivers, clock) = fake_state(test_config(), 16);
    let (_client, mut rx) = attach_client(&mut state);
    let bytes = b"\x1b[?2026hx".to_vec();
    state.handle(StateMsg::Pane(PaneEvent::Output { pane: PANE, bytes }));
    state.render_dirty();
    while rx.try_recv().is_ok() {}
    clock.advance(Duration::from_millis(150));
    state.handle(StateMsg::Deadline);
    state.render_dirty();
    let drew = std::iter::from_fn(|| rx.try_recv().ok()).any(|msg| match msg {
        ServerMessage::Frame(update) => draws(&update, 0, 0, 'x'),
        _ => false,
    });
    assert!(drew, "the deadline showed the held output");
}

#[tokio::test(start_paused = true)]
async fn state_task_wakes_itself_when_escape_is_due() {
    let keys = keyed("C-b", "none", &[("Escape", "new-window")]);
    let rig = Rig::start_keyed(keys);
    let mut rx = rig.create(1).await;
    rig.input(1, b"\x02\x1b").await;
    rig.settle().await;
    assert_eq!(rig.spawned.lock().unwrap().len(), 1);
    let escape_time = Duration::from_millis(10);
    rig.clock.advance(escape_time);
    tokio::time::advance(escape_time).await;
    frame(&mut rx).await;
    assert_eq!(
        rig.spawned.lock().unwrap().len(),
        2,
        "Escape ran new-window"
    );
}

#[tokio::test]
async fn send_keys_binding_types_into_active_pane() {
    let keys = keyed("C-b", "none", &[("s", "send-keys C-w s")]);
    let rig = Rig::start_keyed(keys);
    let (_rx, mut pane) = rig.create_with_pane().await;
    rig.input(1, b"\x02s").await;
    assert_eq!(next_write(&mut pane).await, b"\x17s");
}

#[tokio::test]
async fn send_keys_encodes_arrows_for_the_panes_modes() {
    let keys = keyed("C-b", "none", &[("s", "send-keys Up")]);
    let rig = Rig::start_keyed(keys);
    let (_rx, mut pane) = rig.create_with_pane().await;
    rig.input(1, b"\x02s").await;
    assert_eq!(next_write(&mut pane).await, b"\x1b[A");
    rig.output(b"\x1b[?1h").await;
    rig.input(1, b"\x02s").await;
    assert_eq!(next_write(&mut pane).await, b"\x1bOA");
}

/// The fixture's vim-aware navigation key.
const VIM_AWARE_H: &str =
    "if-pane-command '^g?(view|l?n?vim?x?|fzf)(diff)?$' 'send-keys C-h' 'select-pane -L'";

/// A rig with a split session, `%1` active, whose panes report `process` and
/// where `h` is [`VIM_AWARE_H`].
async fn vim_aware_rig(
    process: Option<&str>,
) -> (
    Rig,
    mpsc::Receiver<PaneRequest>,
    mpsc::Receiver<PaneRequest>,
) {
    let rig = Rig::start_keyed(keyed("C-b", "none", &[("h", VIM_AWARE_H)]));
    *rig.foreground.lock().unwrap() = process.map(str::to_owned);
    let (_rx, first, second) = rig.create_split().await;
    (rig, first, second)
}

#[tokio::test]
async fn vim_pane_takes_then_branch() {
    let (rig, _first, mut second) = vim_aware_rig(Some("nvim")).await;
    rig.input(1, b"\x02h").await;
    assert_eq!(next_write(&mut second).await, b"\x08");
}

#[tokio::test]
async fn shell_pane_takes_else_branch() {
    let (rig, mut first, mut second) = vim_aware_rig(Some("zsh")).await;
    rig.input(1, b"\x02hx").await;
    assert_eq!(next_write(&mut first).await, b"x");
    rig.settle().await;
    assert_no_write(&mut second);
}

#[tokio::test]
async fn unreadable_foreground_takes_else_branch() {
    let (rig, mut first, _second) = vim_aware_rig(None).await;
    rig.input(1, b"\x02hx").await;
    assert_eq!(next_write(&mut first).await, b"x");
}

#[tokio::test]
async fn unreadable_foreground_without_else_does_nothing() {
    let keys = keyed(
        "C-b",
        "none",
        &[("h", "if-pane-command nvim 'send-keys C-h'")],
    );
    let rig = Rig::start_keyed(keys);
    let (_rx, mut pane) = rig.create_with_pane().await;
    rig.input(1, b"\x02hx").await;
    assert_eq!(next_write(&mut pane).await, b"x");
}
