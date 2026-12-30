use super::reload::frames;
use super::wire::Wire;
use super::*;
use flummux_protocol::{Cell, HostColors};

use crate::clock::Clock;
use crate::testing::{PaneRequest, config_from, fake_state};

/// Sends `input` as client 1 and checks the client is detached by request.
async fn assert_input_detaches(rig: &Rig, rx: &mut OutboxReceiver, input: &[u8]) {
    rig.request(1, ClientMessage::Input(input.to_vec())).await;
    let reason = DetachReason::Requested {
        session: "w".into(),
    };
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

/// Types `keys` as client 1, ending in an `x` that `first` is to receive, and
/// asserts that `second` receives nothing.
async fn assert_typed_into_only(
    rig: &Rig,
    keys: &[u8],
    first: &mut FakePane,
    second: &mut FakePane,
) {
    rig.input(1, keys).await;
    assert_eq!(next_write(first).await, b"x");
    rig.settle().await;
    assert_no_write(second);
}

/// Asserts that nothing has been written to `pane` so far.
pub(super) fn assert_no_write(pane: &mut FakePane) {
    for request in pane.take() {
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
    let spawned = rig.spawns(2).await;
    assert_eq!(spawned.len(), 2);
    assert_eq!(spawned[1].0, PaneId(1));
    assert_eq!(spawned[1].2, Size { cols: 9, rows: 5 });
    assert_no_write(&mut first);
}

#[tokio::test]
async fn a_chord_in_one_read_switches_the_table_before_its_next_key() {
    let keys = key_table(
        "C-b",
        "none",
        10,
        &[
            (Table::Prefix, "r", "switch-client -T t", false),
            (Table::Named("t".into()), "h", "split-window -h", false),
        ],
    );
    let rig = Rig::start_keyed(keys);
    let (_rx, mut first) = rig.create_with_pane().await;
    rig.input(1, b"\x02rh").await;
    let spawned = rig.spawns(2).await;
    assert_eq!(spawned.len(), 2);
    assert_eq!(spawned[1].0, PaneId(1));
    assert_no_write(&mut first);
}

#[tokio::test]
async fn prefix_c_opens_a_window_that_receives_typing() {
    let rig = Rig::start();
    let (mut rx, mut first) = rig.create_with_pane().await;
    rig.output(b"old").await;
    rig.settle().await;
    rig.input(1, b"\x02cnew").await;
    let spawned = rig.spawns(2).await;
    assert_eq!(spawned.len(), 2);
    assert_eq!(spawned[1].0, PaneId(1));
    assert_eq!(spawned[1].2, SIZE);
    let mut second = rig.pane(PaneId(1)).await;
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
    let mut second = rig.pane(PaneId(1)).await;
    assert_eq!(next_write(&mut second).await, b"ab");
    assert_no_write(&mut first);
    rig.input(1, b"\x02;c").await;
    assert_eq!(next_write(&mut first).await, b"c");
    assert_no_write(&mut second);
}

#[tokio::test]
async fn prefix_ctrl_o_rotates_the_window_and_the_pane_that_arrives_takes_the_keys() {
    let rig = Rig::start();
    let (_rx, mut first, mut second) = rig.create_split().await;
    assert_typed_into_only(&rig, b"\x02\x0fx", &mut first, &mut second).await;
}

#[tokio::test]
async fn bindings_work_while_the_pane_is_at_its_backlog_bound() {
    let rig = Rig::start_with_backlog_bytes(1);
    let mut rx = rig.create(1).await;
    // Nothing drains the fake pane, so this fills its one-byte backlog.
    rig.input(1, b"x").await;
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
    let mut second = rig.pane(PaneId(1)).await;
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
    let mut second = rig.pane(PaneId(1)).await;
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
    assert_eq!(rig.spawns(2).await.len(), 2);
    assert_no_write(&mut first);
}

/// Drains `pane` and says whether it was sent a size since the last look.
fn resized(pane: &mut FakePane) -> bool {
    pane.take()
        .iter()
        .any(|request| matches!(request, PaneRequest::Resize(_)))
}

#[tokio::test]
async fn repeatable_key_needs_no_prefix_within_repeat_time() {
    let rig = Rig::start();
    let _rx = rig.create(1).await;
    rig.input(1, b"\x02\"").await;
    let mut split = rig.pane(PaneId(1)).await;
    resized(&mut split);
    rig.input(1, b"\x02\x1b[1;5A").await;
    rig.settle().await;
    assert!(resized(&mut split));
    rig.clock.advance(Duration::from_millis(100));
    rig.input(1, b"\x1b[1;5B").await;
    rig.settle().await;
    assert!(resized(&mut split));
    rig.clock.advance(Duration::from_millis(501));
    rig.input(1, b"\x1b[1;5B").await;
    rig.settle().await;
    assert!(!resized(&mut split));
}

/// Connects client 1 to a new session, with its first pane started.
pub(super) fn attach_client(state: &mut State) -> (ClientId, OutboxReceiver) {
    let (tx, rx) = outbox::recording(OUTBOX);
    let client = ClientId(1);
    state.handle(connected(client, tx));
    let msg = new_session(true);
    state.handle(StateMsg::ClientRequest { client, msg });
    state.start_queued_panes();
    (client, rx)
}

/// A state whose prefix table binds Escape to `command`.
fn escape_bound(command: &str) -> (State, Spawned, ManualClock) {
    let keys = keyed("C-b", "none", &[("Escape", command)]);
    let config = ServerConfig {
        keys,
        ..line_config()
    };
    let (state, spawned, _receivers, clock) = fake_state(config, INPUT_BACKLOG);
    (state, spawned, clock)
}

#[test]
fn deadline_message_expires_escape() {
    let (mut state, spawned, clock) = escape_bound("new-window");
    let (client, mut rx) = attach_client(&mut state);
    assert_eq!(state.next_deadline(), None);
    let msg = ClientMessage::Input(b"\x02\x1b".to_vec());
    state.handle(StateMsg::ClientRequest { client, msg });
    assert_eq!(
        state.next_deadline(),
        Some(clock.now() + Duration::from_millis(10))
    );
    state.handle(StateMsg::Deadline);
    state.start_queued_panes();
    assert_eq!(spawned.lock().unwrap().len(), 1, "not due yet");
    clock.advance(Duration::from_millis(10));
    state.handle(StateMsg::Deadline);
    state.start_queued_panes();
    assert_eq!(spawned.lock().unwrap().len(), 2, "Escape ran new-window");
    assert_eq!(state.next_deadline(), None);
    while let Ok(msg) = rx.try_recv() {
        assert!(!matches!(msg, ServerMessage::Error { .. }), "{msg:?}");
    }
}

#[test]
fn a_bound_key_still_runs_over_a_key_mode_dead_pane() {
    let config = config_from("[options]\nremain-on-exit = \"key\"\n");
    let (mut state, spawned, _receivers, _clock) = fake_state(config, INPUT_BACKLOG);
    let (client, _rx) = attach_client(&mut state);
    state.handle(process_exit(PANE));
    let typed = |state: &mut State, bytes: &[u8]| {
        let msg = ClientMessage::Input(bytes.to_vec());
        state.handle(StateMsg::ClientRequest { client, msg });
        state.start_queued_panes();
        state.focus(client).map(|focus| focus.pane)
    };
    assert_eq!(typed(&mut state, b"\x02c"), Some(PaneId(1)));
    assert_eq!(spawned.lock().unwrap().len(), 2, "new-window ran");
    assert_eq!(
        typed(&mut state, b"\x02l"),
        Some(PANE),
        "%0 is still there to go back to"
    );
    assert_eq!(
        typed(&mut state, b"x"),
        Some(PaneId(1)),
        "typing closed %0 and its window"
    );
}

#[test]
fn deadline_releases_a_held_update() {
    let (mut state, _spawned, _receivers, clock) = fake_state(test_config(), INPUT_BACKLOG);
    let (_client, mut rx) = attach_client(&mut state);
    let bytes = b"\x1b[?2026hx".to_vec();
    let next = NextRead::new().0;
    state.handle(StateMsg::Pane(PaneEvent::Output {
        pane: PANE,
        bytes,
        next,
    }));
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
    assert_eq!(rig.spawns(1).await.len(), 1);
    let escape_time = Duration::from_millis(10);
    rig.clock.advance(escape_time);
    tokio::time::advance(escape_time).await;
    frame(&mut rx).await;
    assert_eq!(rig.spawns(2).await.len(), 2, "Escape ran new-window");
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
async fn vim_aware_rig(process: Option<&str>) -> (Rig, FakePane, FakePane) {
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
    assert_typed_into_only(&rig, b"\x02hx", &mut first, &mut second).await;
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

#[tokio::test]
async fn a_refused_keystroke_before_the_last_pane_exits_reports_no_error() {
    let rig = Rig::start_with_backlog_bytes(1);
    let mut rx = rig.create(1).await;
    rig.input(1, b"x").await;
    rig.input(1, b"y").await;
    rig.send(process_exit(PANE)).await;
    loop {
        match recv(&mut rx).await {
            ServerMessage::Detached { reason } => {
                assert_eq!(reason, DetachReason::SessionExited);
                break;
            }
            ServerMessage::Error { message } => panic!("an Error came first: {message}"),
            _ => {}
        }
    }
}

#[test]
fn a_held_escape_whose_binding_fails_shows_the_error() {
    let (mut state, _spawned, clock) = escape_bound("last-pane");
    let (client, mut rx) = attach_client(&mut state);
    let msg = ClientMessage::Input(b"\x02\x1b".to_vec());
    state.handle(StateMsg::ClientRequest { client, msg });
    clock.advance(Duration::from_millis(10));
    state.handle(StateMsg::Deadline);
    state.render_dirty();
    let mut last = None;
    while let Ok(msg) = rx.try_recv() {
        match msg {
            ServerMessage::Error { .. } => panic!("no Error is sent: {msg:?}"),
            ServerMessage::Frame(update) => last = Some(update),
            _ => {}
        }
    }
    let (row, reversed) = message::bottom(&last.expect("a frame")).expect("bottom row");
    assert!(row.starts_with("no last pane") && reversed, "{row:?}");
}

/// A rig whose prefix key `K` runs `command`.
fn k_bound(command: &str) -> Rig {
    Rig::start_with_lines(key_table(
        "C-b",
        "none",
        0,
        &[(Table::Prefix, "K", command, false)],
    ))
}

#[tokio::test]
async fn a_key_bound_with_a_target_acts_on_it() {
    let rig = k_bound("kill-pane -t %0");
    let (_rx, mut first, mut second) = rig.create_split().await;
    rig.input(1, b"\x02K").await;
    let closed = timeout(GUARD, first.next_write()).await;
    assert_eq!(closed.expect("in time"), None, "%0 was closed");
    rig.input(1, b"x").await;
    assert_eq!(next_write(&mut second).await, b"x");
}

#[tokio::test]
async fn a_key_bound_to_join_pane_moves_the_pane_it_names() {
    let rig = k_bound("join-pane -s %0");
    let (_rx, mut first, _second) = rig.create_split().await;
    rig.input(1, b"\x02K").await;
    rig.input(1, b"x").await;
    assert_eq!(next_write(&mut first).await, b"x");
}

#[tokio::test]
async fn a_key_whose_target_is_missing_shows_the_error() {
    assert_failed_key_shows("select-window -t @9", "can't find window: @9").await;
}

#[tokio::test]
async fn a_key_bound_to_join_pane_with_a_missing_pane_shows_the_error() {
    assert_failed_key_shows("join-pane -s %9", "can't find pane: %9").await;
}

#[tokio::test]
async fn a_rename_key_whose_target_is_missing_shows_the_error() {
    assert_failed_key_shows("rename-window -t @9", "can't find window: @9").await;
}

/// Asserts that the key `K`, bound to `command`, shows `message` on the
/// client's bottom row and leaves typing to the pane.
async fn assert_failed_key_shows(command: &str, message: &str) {
    let rig = k_bound(command);
    let (mut rx, mut pane) = rig.create_with_pane().await;
    let wide = Size {
        cols: 30,
        rows: SIZE.rows,
    };
    rig.request(1, ClientMessage::Resize(wide)).await;
    rig.input(1, b"\x02K").await;
    rig.settle().await;
    let shown = frames(&mut rx).pop().expect("a frame");
    let row: String = (0..wide.cols)
        .filter_map(|col| cell_at(&shown, SIZE.rows - 1, col))
        .map(|cell| cell.ch)
        .collect();
    assert!(row.starts_with(message), "{row:?}");
    rig.input(1, b"x").await;
    assert_eq!(next_write(&mut pane).await, b"x");
}

/// `msg`, a request that attaches, from a terminal whose erase character is
/// `erase`.
fn erasing(mut msg: ClientMessage, erase: u8) -> ClientMessage {
    match &mut msg {
        ClientMessage::NewSession(NewSession {
            attach: Some(terminal),
            ..
        })
        | ClientMessage::AttachSession { terminal, .. } => terminal.erase = erase,
        other => panic!("{other:?} attaches no terminal"),
    }
    msg
}

/// Regression for #145: `^H` from a terminal that erases with it is
/// Backspace, and stays `^H` from any other.
#[test]
fn each_clients_erase_byte_is_its_own() {
    let mut wire = Wire::connect(test_config(), INPUT_BACKLOG, 2);
    wire.request(1, erasing(new_session(true), 0x08));
    wire.state.start_queued_panes();
    wire.request(2, attach_session("w", SIZE));
    wire.request(1, ClientMessage::Input(b"a\x08".to_vec()));
    wire.request(2, ClientMessage::Input(b"b\x08".to_vec()));
    assert_eq!(wire.typed(0), b"a\x7fb\x08");

    wire.request(2, erasing(attach_session("w", SIZE), 0x08));
    wire.request(2, ClientMessage::Input(b"\x08".to_vec()));
    assert_eq!(wire.typed(0), b"\x7f");
}

/// The colours a client sends count for output read after them.
#[test]
fn a_clients_colours_answer_its_panes_query() {
    let mut wire = Wire::in_session();
    let colors = HostColors {
        fg: None,
        bg: Some([0x12, 0x34, 0x56]),
    };
    wire.request(1, ClientMessage::HostColors(colors));
    wire.state.pane_output(PANE, b"\x1b]11;?\x1b\\");
    assert_eq!(wire.typed(0), b"\x1b]11;rgb:1212/3434/5656\x1b\\");
}
