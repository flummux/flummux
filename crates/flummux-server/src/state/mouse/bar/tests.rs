use std::time::Duration;

use flummux_config::StatusPosition;
use flummux_protocol::Size;

use crate::command::{Command, WindowTarget};
use crate::keys::{Button, Mods, MouseEvent, MouseKind};
use crate::model::{ClientId, SessionId, WindowId};
use crate::outbox::{self, OutboxReceiver};
use crate::settings::ServerConfig;
use crate::state::harness::{Harness, INPUT_BACKLOG, P0, drain, human};

const LEFT: MouseKind = MouseKind::Press(Button::Left);
const RELEASE: MouseKind = MouseKind::Release(Button::Left);
/// What a program says to ask for button-event tracking in SGR form.
const WANTS_MOUSE: &[u8] = b"\x1b[?1002h\x1b[?1006h";

fn bar_options(options: &mut flummux_config::Options, position: StatusPosition) {
    options.mouse = true;
    options.status_position = position;
    options.window_status_format = "#I:w".into();
    options.window_status_current_format = "#I:w*".into();
    options.status_right = "R".into();
}

/// Client 1 (80x24, recording outbox) on session `a` with the mouse on and
/// the bar at `position`, reading `[a] 0:w* 1:w 2:w` and `R` at column 79:
/// windows `@0` (active, `%0` asking for the mouse), `one`, `two`.
fn three_windows(position: StatusPosition) -> (Harness, OutboxReceiver, [WindowId; 3]) {
    let (mut h, rx) = Harness::viewing_options(|o| bar_options(o, position));
    let (one, _) = h.new_window(0, false);
    let (two, _) = h.new_window(0, false);
    h.state.pane_output(P0, WANTS_MOUSE);
    h.state.render_dirty();
    (h, rx, [WindowId(0), one, two])
}

fn press(h: &mut Harness, kind: MouseKind, col: u16, row: u16) {
    let event = MouseEvent {
        kind,
        col,
        row,
        mods: Mods::default(),
    };
    h.state.mouse(ClientId(1), event);
}

fn active(h: &Harness) -> WindowId {
    h.session(0).active
}

/// Presses the left button on the entry of `one` on the bar's `row` and
/// asserts it is selected and the bar redrawn.
fn assert_click_selects(position: StatusPosition, row: u16) {
    let (mut h, _rx, [first, one, _]) = three_windows(position);
    press(&mut h, LEFT, 10, row);
    press(&mut h, RELEASE, 10, row);
    assert_eq!(active(&h), one);
    assert_eq!(h.session(0).last_window, Some(first));
    assert!(h.frame_row(1, row).starts_with("[a] 0:w 1:w* 2:w"));
    assert_eq!(h.typed(0), Vec::<Vec<u8>>::new());
}

#[test]
fn a_click_on_a_window_in_a_bottom_bar_selects_it() {
    assert_click_selects(StatusPosition::Bottom, 23);
}

#[test]
fn a_click_on_a_window_in_a_top_bar_selects_it() {
    assert_click_selects(StatusPosition::Top, 0);
}

#[test]
fn a_click_on_the_bar_outside_every_entry_changes_nothing() {
    let (mut h, _rx, [first, ..]) = three_windows(StatusPosition::Bottom);
    for col in [0, 3, 8, 12, 40, 79] {
        for button in [Button::Left, Button::Middle, Button::Right] {
            press(&mut h, MouseKind::Press(button), col, 23);
            press(&mut h, MouseKind::Release(button), col, 23);
        }
    }
    assert_eq!(active(&h), first);
    assert_eq!(h.session(0).last_window, None);
    assert_eq!(h.focus_of(0), (P0, None));
    assert_eq!(h.typed(0), Vec::<Vec<u8>>::new());
}

#[test]
fn a_click_on_the_current_window_or_with_another_button_selects_nothing() {
    let (mut h, _rx, [first, ..]) = three_windows(StatusPosition::Bottom);
    press(&mut h, LEFT, 5, 23);
    assert_eq!(h.session(0).last_window, None);
    press(&mut h, MouseKind::Press(Button::Right), 10, 23);
    press(&mut h, MouseKind::Press(Button::Middle), 10, 23);
    assert_eq!(active(&h), first);
}

#[test]
fn the_wheel_over_an_entry_steps_through_the_windows() {
    let (mut h, _rx, [first, one, two]) = three_windows(StatusPosition::Bottom);
    let turn = |h: &mut Harness, kind, col, expected| {
        press(h, kind, col, 23);
        assert_eq!(active(h), expected);
        h.state.render_dirty();
    };
    turn(&mut h, MouseKind::WheelDown, 5, one);
    turn(&mut h, MouseKind::WheelDown, 5, two);
    turn(&mut h, MouseKind::WheelDown, 5, first);
    turn(&mut h, MouseKind::WheelUp, 5, two);
    turn(&mut h, MouseKind::WheelUp, 40, two);
    turn(&mut h, MouseKind::WheelUp, 0, two);
    assert_eq!(h.typed(0), Vec::<Vec<u8>>::new());
    assert_eq!(h.pane(0).screen.scroll_position().0, 0);
}

/// Clients 1 (outbox keeping only the latest frame) and 2 on session `a`,
/// whose bar reads `[a] 0:w* 1:w 2:w`; client 1 has taken its first frame.
fn behind_client_2(position: StatusPosition) -> (Harness, [OutboxReceiver; 2], [WindowId; 3]) {
    let mut config = flummux_config::Config::default();
    bar_options(&mut config.options, position);
    let resolved = ServerConfig::resolve(&config, Some("/bin/sh")).unwrap();
    let mut h = Harness::configured(resolved, INPUT_BACKLOG);
    let (tx, mut one) = outbox::channel(8);
    h.state.add_client(ClientId(1), tx, Size::new(80, 24));
    let two = h.client(2, 80, 24);
    h.create(Some("a"));
    h.attach(1, Some("a")).unwrap();
    h.attach(2, Some("a")).unwrap();
    let (w1, _) = h.new_window(0, false);
    let (w2, _) = h.new_window(0, false);
    h.settle();
    h.state.render_dirty();
    drain(&mut one);
    (h, [one, two], [WindowId(0), w1, w2])
}

/// Client 2 runs `cmd`; client 1's frame of the result waits in its outbox.
fn changed_by_client_2(h: &mut Harness, cmd: Command) {
    h.run(human(2), cmd).unwrap();
    h.state.render_dirty();
    assert!(h.state.clients[&ClientId(1)].tx.frame_waiting());
}

#[test]
fn a_press_or_turn_placed_with_a_frame_of_another_window_is_dropped() {
    let (mut h, [mut one_rx, _two], [_, one, two]) = behind_client_2(StatusPosition::Bottom);
    let select = Command::SelectWindow {
        session: SessionId(0),
        target: WindowTarget::Id(one),
    };
    changed_by_client_2(&mut h, select);
    press(&mut h, LEFT, 14, 23);
    press(&mut h, MouseKind::WheelDown, 5, 23);
    assert_eq!(active(&h), one);
    drain(&mut one_rx);
    press(&mut h, LEFT, 14, 23);
    assert_eq!(active(&h), two);
}

#[test]
fn a_click_on_a_window_closed_since_the_frame_changes_nothing() {
    let (mut h, [_one, _two], [first, _, closed]) = behind_client_2(StatusPosition::Bottom);
    changed_by_client_2(&mut h, Command::KillWindow { window: closed });
    press(&mut h, LEFT, 14, 23);
    assert_eq!(active(&h), first);
}

#[test]
fn a_message_over_the_bar_hides_its_entries() {
    let (mut h, _rx, [first, one, _]) = three_windows(StatusPosition::Bottom);
    let show = Command::DisplayMessage {
        client: ClientId(1),
        text: "hi".into(),
    };
    h.run(human(1), show).unwrap();
    h.state.render_dirty();
    press(&mut h, LEFT, 10, 23);
    assert_eq!(active(&h), first);
    h.clock.advance(Duration::from_secs(1));
    h.state.expire_messages();
    h.state.render_dirty();
    press(&mut h, LEFT, 10, 23);
    assert_eq!(active(&h), one);
}
