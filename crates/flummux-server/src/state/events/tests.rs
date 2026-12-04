use flummux_config::Options;
use flummux_protocol::{Attrs, Color, Size};

use super::super::harness::{Command, Harness, P0, P1, WindowId, human};
use super::*;
use crate::clock::Clock;
use crate::command::{Axis, WindowTarget};
use crate::render::{BorderStyle, PulseOptions};
use crate::settings::ServerConfig;

#[test]
fn focus_is_the_attached_sessions_active_pane() {
    let mut h = Harness::safe();
    h.create(Some("a"));
    h.create(Some("b"));
    assert_eq!(h.state.focus(ClientId(1)), None);
    let _rx = h.client(1, 80, 24);
    assert_eq!(h.state.focus(ClientId(1)), None);
    h.attach(1, Some("b")).unwrap();
    let focus = Focus {
        session: SessionId(1),
        window: WindowId(1),
        pane: PaneId(1),
    };
    assert_eq!(h.state.focus(ClientId(1)), Some(focus));
}

#[test]
fn zoomed_view_is_the_active_pane_over_the_whole_window() {
    let (mut h, _rx) =
        Harness::viewing_split(&[(0, Axis::LeftRight, false), (0, Axis::TopBottom, true)]);
    h.state.pane_output(PaneId(2), b"zoomed");
    let zoom = Command::ZoomPane {
        window: WindowId(0),
    };
    h.run(human(1), zoom).unwrap();
    let view = h.state.view(SessionId(0)).unwrap();
    let [shown] = &view.panes[..] else {
        panic!("a zoomed view shows one pane: {:?}", view.panes.len());
    };
    assert_eq!((shown.rect.col, shown.rect.row), (0, 0));
    assert_eq!(shown.rect.size(), Size::new(80, 24));
    assert_eq!(shown.snapshot.cells[0].ch, 'z');
    assert_eq!((view.separators.len(), view.active), (0, 0));
}

/// Client 1 viewing session `$0` split into `%0 | %1`, with `%0`
/// active and nothing waiting to be drawn.
fn split_pair() -> (Harness, mpsc::Receiver<ServerMessage>) {
    let (mut h, rx) = Harness::viewing_split(&[(0, Axis::LeftRight, false)]);
    h.take_dirty(0);
    (h, rx)
}

/// The pulse `pane`'s border is drawn with in session `$0`'s view.
fn border(h: &Harness, pane: PaneId) -> Option<Pulse> {
    let view = h.state.view(SessionId(0)).unwrap();
    let rects = h.window_of(0).visible_rects();
    let index = rects.iter().position(|(id, _)| *id == pane).unwrap();
    view.panes[index].border
}

/// The pulse `age` ticks after a highlight began.
fn pulse_at(age: u64) -> Pulse {
    Pulse {
        options: PulseOptions::default(),
        age,
    }
}

#[test]
fn ticks_pulse_a_highlight_then_settle() {
    let (mut h, _rx) = split_pair();
    for _ in 0..7 {
        h.state.tick();
    }
    assert!(
        !h.take_dirty(0),
        "ticks with nothing highlighted draw nothing"
    );
    h.state.set_highlight(P1, true);
    assert!(h.take_dirty(0), "a new highlight is drawn");
    assert_eq!(border(&h, P1), Some(pulse_at(0)));
    for age in 1..=PULSE_TICKS {
        assert!(h.state.is_animating(), "still pulsing before tick {age}");
        h.state.tick();
        assert!(h.take_dirty(0), "tick {age} redraws the pulse");
        assert_eq!(border(&h, P1), Some(pulse_at(age)), "age {age}");
        assert_eq!(border(&h, P0), None);
    }
    assert!(!h.state.is_animating(), "the pulse ends after PULSE_TICKS");
    h.state.tick();
    assert!(!h.take_dirty(0), "a steady highlight needs no redraw");
    let steady = border(&h, P1).unwrap().style(BorderStyle::PLAIN);
    assert_eq!((steady.fg, steady.attrs), (Color::Indexed(3), Attrs::EMPTY));
}

#[test]
fn rehighlighting_restarts_the_pulse() {
    let (mut h, _rx) = split_pair();
    h.state.set_highlight(P1, true);
    for _ in 1..PULSE_TICKS {
        h.state.tick();
    }
    h.state.set_highlight(P1, true);
    assert_eq!(border(&h, P1), Some(pulse_at(0)));
    for _ in 1..PULSE_TICKS {
        h.state.tick();
    }
    assert!(
        h.state.is_animating(),
        "the restarted pulse runs its full time"
    );
    h.state.tick();
    assert!(!h.state.is_animating());
}

#[test]
fn highlight_in_a_hidden_window_does_not_animate() {
    let (mut h, _rx) = Harness::viewing(16);
    h.new_window(0, true);
    h.take_dirty(0);
    h.state.set_highlight(P0, true);
    assert!(!h.state.is_animating());
    assert!(!h.take_dirty(0), "a hidden highlight draws nothing");
    h.state.tick();
    assert!(!h.take_dirty(0), "a hidden pulse draws nothing");
    let back = Command::SelectWindow {
        session: SessionId(0),
        target: WindowTarget::Last,
    };
    h.run(human(1), back).unwrap();
    assert!(h.state.is_animating(), "it pulses once its window is shown");
}

#[test]
fn clearing_a_highlight_restores_plain_borders() {
    let (mut h, _rx) = split_pair();
    h.state.set_highlight(PaneId(99), true);
    h.state.set_highlight(P1, true);
    for _ in 0..3 {
        h.state.tick();
    }
    h.take_dirty(0);
    h.state.set_highlight(P1, false);
    assert!(h.take_dirty(0), "clearing a highlight is drawn");
    assert!(!h.state.is_animating());
    let view = h.state.view(SessionId(0)).unwrap();
    assert!(view.panes.iter().all(|pane| pane.border.is_none()));
    h.state.tick();
    assert!(!h.take_dirty(0));
}

#[test]
fn zoomed_view_carries_the_active_panes_highlight() {
    let (mut h, _rx) = split_pair();
    h.state.set_highlight(P0, true);
    h.state.tick();
    h.run(
        human(1),
        Command::ZoomPane {
            window: WindowId(0),
        },
    )
    .unwrap();
    let view = h.state.view(SessionId(0)).unwrap();
    assert_eq!(view.panes[0].border, Some(pulse_at(1)));
}

#[test]
fn display_message_replaces_the_one_showing_and_needs_a_known_client() {
    let (mut h, _rx) = Harness::viewing(16);
    let show = |client: u64, text: &str| Command::DisplayMessage {
        client: ClientId(client),
        text: text.to_owned(),
    };
    h.run(human(1), show(1, "first")).unwrap();
    h.run(human(1), show(1, "second")).unwrap();
    let shown = h.state.clients[&ClientId(1)].message.clone();
    assert_eq!(shown.map(|m| m.text).as_deref(), Some("second"));
    let err = h.run(human(1), show(7, "x")).unwrap_err();
    assert_eq!(err.to_string(), "can't find client: client 7");
}

/// Shows `text` on client 1's bottom row.
fn show_message(h: &mut Harness, text: &str) {
    let cmd = Command::DisplayMessage {
        client: ClientId(1),
        text: text.into(),
    };
    h.run(human(1), cmd).unwrap();
}

/// `h` with client 1 attached to a session, showing the message "hi".
fn showing_message(mut h: Harness) -> (Harness, mpsc::Receiver<ServerMessage>) {
    let rx = h.client(1, 80, 24);
    h.create(Some("a"));
    h.attach(1, Some("a")).unwrap();
    show_message(&mut h, "hi");
    (h, rx)
}

/// A harness with `edit` applied to its options and the message "hi" on
/// client 1, which stays until a key because `display-time` is 0.
fn harness_with_lasting_message(
    edit: impl FnOnce(&mut Options),
) -> (Harness, mpsc::Receiver<ServerMessage>) {
    showing_message(Harness::with_options(|o| {
        o.display_time = 0;
        edit(o);
    }))
}

fn has_message(h: &Harness) -> bool {
    h.state.clients[&ClientId(1)].message.is_some()
}

#[test]
fn host_reports_do_not_clear_the_message_but_keys_do() {
    let (mut h, _rx) = harness_with_lasting_message(|o| {
        o.focus_events = true;
        o.mouse = true;
    });
    h.state.feed_keys(ClientId(1), b"\x1b[O\x1b[I");
    h.state.feed_keys(ClientId(1), b"\x1b[<0;5;5M\x1b[<0;5;5m");
    assert!(has_message(&h));
    h.state.feed_keys(ClientId(1), b"x");
    assert!(!has_message(&h));
}

/// A harness under `config_text` showing a lasting message, which has typed
/// `first` and then `read`: nothing comes of `read`, and when the deadline
/// passes it is forwarded as typed and the message goes.
fn assert_deadline_clears_the_message(config_text: &str, first: &[u8], read: &[u8]) {
    let config = flummux_config::parse(config_text).unwrap();
    let resolved = ServerConfig::resolve(&config, Some("/bin/sh")).unwrap();
    let (mut h, _rx) = showing_message(Harness::configured(resolved, 16));
    h.state.feed_keys(ClientId(1), first);
    show_message(&mut h, "hi");
    assert_eq!(h.state.feed_keys(ClientId(1), read), []);
    assert!(has_message(&h));
    h.clock.advance(Duration::from_millis(10));
    let [(_, actions)] = &h.state.expire_keys()[..] else {
        panic!("the held key was due");
    };
    assert_eq!(actions, &[InputAction::Forward(read.to_vec())]);
    assert!(!has_message(&h));
}

/// Options for a lasting message, with `M-h` bound at the root so that an
/// Escape typed without the prefix is held for `escape-time`.
const ROOT_BOUND: &str =
    "[options]\ndisplay-time = 0\n[root-bindings]\n\"M-h\" = \"select-pane -L\"";

#[test]
fn the_prefix_alone_clears_the_message() {
    let (mut h, _rx) = harness_with_lasting_message(|_| {});
    assert_eq!(h.state.feed_keys(ClientId(1), b"\x02"), []);
    assert!(!has_message(&h));
}

#[test]
fn a_held_escape_resolved_by_the_deadline_clears_the_message() {
    assert_deadline_clears_the_message(ROOT_BOUND, b"", b"\x1b");
}

#[test]
fn a_part_way_root_key_forwarded_by_the_deadline_clears_the_message() {
    assert_deadline_clears_the_message(ROOT_BOUND, b"", b"\x1b[1;");
}

#[test]
fn a_repeat_window_partial_resolved_by_the_deadline_clears_the_message() {
    let options = "[options]\ndisplay-time = 0\n";
    assert_deadline_clears_the_message(options, b"\x02\x1b[1;5A", b"\x1b[");
}

#[test]
fn message_is_laid_out_again_when_the_client_resizes() {
    let (mut h, _rx) = Harness::viewing(16);
    show_message(&mut h, "a long message");
    let cells = |h: &Harness| {
        h.state.clients[&ClientId(1)]
            .message
            .as_ref()
            .unwrap()
            .cells
            .len()
    };
    assert_eq!(cells(&h), 80);
    h.state
        .resize_client(ClientId(1), Size::new(5, 24))
        .unwrap();
    assert_eq!(cells(&h), 5);
}

#[test]
fn display_time_zero_keeps_the_message_until_a_key() {
    let (mut h, _rx) = harness_with_lasting_message(|_| {});
    assert_eq!(h.state.next_deadline(), None);
    h.clock.advance(Duration::from_secs(3600));
    h.state.expire_messages();
    assert!(has_message(&h));
    h.state.feed_keys(ClientId(1), b"x");
    assert!(!has_message(&h));
}

const BSU: &[u8] = b"\x1b[?2026h";
const ESU: &[u8] = b"\x1b[?2026l";

fn first_cell(h: &Harness) -> char {
    h.state.view(SessionId(0)).unwrap().panes[0].snapshot.cells[0].ch
}

/// Feeds `parts` to the first pane as one read, and says whether the
/// session was redrawn and what its first cell shows.
fn drawn_after(h: &mut Harness, parts: &[&[u8]]) -> (bool, char) {
    h.state.pane_output(P0, &parts.concat());
    (h.take_dirty(0), first_cell(h))
}

/// Moves the clock on by `ms`, ends the held updates that are due and says
/// whether the session was redrawn.
fn redrawn_after(h: &mut Harness, ms: u64) -> bool {
    h.clock.advance(Duration::from_millis(ms));
    h.state.expire_syncs();
    h.take_dirty(0)
}

fn sync_harness() -> Harness {
    let mut h = Harness::safe();
    h.create(Some("a"));
    h.take_dirty(0);
    h
}

#[test]
fn output_inside_an_update_is_not_drawn_until_it_ends() {
    let mut h = sync_harness();
    assert_eq!(
        drawn_after(&mut h, &[BSU, b"x"]),
        (true, ' '),
        "the screen as the update began is drawn"
    );
    assert_eq!(drawn_after(&mut h, &[ESU]), (true, 'x'));
}

#[test]
fn an_update_that_never_ends_is_shown_after_the_deadline() {
    let mut h = sync_harness();
    h.state.pane_output(P0, &[BSU, b"x"].concat());
    h.take_dirty(0);
    assert!(!redrawn_after(&mut h, 149));
    assert_eq!(first_cell(&h), ' ');
    assert!(redrawn_after(&mut h, 1));
    assert_eq!(first_cell(&h), 'x');
    h.state.pane_output(P0, b"y");
    assert!(h.take_dirty(0));
    assert_eq!(first_cell(&h), 'x');
}

#[test]
fn the_sync_deadline_is_the_next_deadline() {
    let mut h = sync_harness();
    assert_eq!(h.state.next_deadline(), None);
    let start = h.clock.now();
    h.state.pane_output(P0, &[BSU, b"x"].concat());
    assert_eq!(h.state.next_deadline(), Some(start + SYNC_TIMEOUT));
    h.state.pane_output(P0, ESU);
    assert_eq!(h.state.next_deadline(), None);
}

#[test]
fn a_resize_ends_the_deadline_of_the_update_it_ended() {
    let (mut h, _rx) = Harness::viewing(16);
    h.state.pane_output(P0, BSU);
    assert!(h.state.next_deadline().is_some());
    h.clock.advance(Duration::from_millis(100));
    h.resize(1, Size::new(60, 20)).unwrap();
    assert_eq!(h.state.next_deadline(), None);
    h.state.pane_output(P0, &[BSU, b"x"].concat());
    redrawn_after(&mut h, 60);
    assert_eq!(first_cell(&h), ' ', "the new freeze is still held");
    assert_eq!(
        h.state.next_deadline(),
        Some(h.clock.now() + Duration::from_millis(90))
    );
}

#[test]
fn a_second_begin_keeps_the_first_timestamp() {
    let mut h = sync_harness();
    let start = h.clock.now();
    h.state.pane_output(P0, BSU);
    h.clock.advance(Duration::from_millis(100));
    h.state.pane_output(P0, BSU);
    assert_eq!(h.state.next_deadline(), Some(start + SYNC_TIMEOUT));
}

#[test]
fn an_update_closing_on_a_hidden_pane_draws_nothing() {
    let mut h = sync_harness();
    h.new_window(0, false);
    h.take_dirty(0);
    h.state.pane_output(P1, &[BSU, b"x", ESU].concat());
    assert!(!h.take_dirty(0));
    assert_eq!(h.state.next_deadline(), None);
}

/// A session whose window is split in two, zoomed on the first pane, so
/// the second is hidden.
fn zoomed_sync_harness() -> Harness {
    let mut h = sync_harness();
    assert_eq!(h.split(0, Axis::LeftRight, false), P1);
    h.run(
        human(0),
        Command::ZoomPane {
            window: WindowId(0),
        },
    )
    .unwrap();
    h.take_dirty(0);
    h
}

#[test]
fn an_update_expiring_on_a_pane_hidden_by_zoom_draws_nothing() {
    let mut h = zoomed_sync_harness();
    h.state.pane_output(P1, BSU);
    assert!(!h.take_dirty(0));
    let held = u64::try_from(SYNC_TIMEOUT.as_millis()).unwrap();
    assert!(!redrawn_after(&mut h, held));
    assert_eq!(h.state.next_deadline(), None);
}

#[test]
fn output_on_a_pane_hidden_by_zoom_draws_nothing() {
    let mut h = zoomed_sync_harness();
    h.state.pane_output(P1, b"x");
    assert!(!h.take_dirty(0));
    h.state.pane_output(P0, b"x");
    assert!(h.take_dirty(0));
}

#[test]
fn output_after_a_released_update_renders_at_once() {
    let mut h = sync_harness();
    h.state.pane_output(P0, BSU);
    h.clock.advance(SYNC_TIMEOUT);
    h.state.expire_syncs();
    h.take_dirty(0);
    assert_eq!(h.state.next_deadline(), None);
    for _ in 0..2 {
        h.state.pane_output(P0, b"z");
        assert!(h.take_dirty(0));
    }
    assert_eq!(h.state.next_deadline(), None);
}

#[test]
fn output_before_a_begin_in_the_same_read_is_drawn() {
    let mut h = sync_harness();
    assert_eq!(drawn_after(&mut h, &[b"x", BSU, b"\ry"]), (true, 'x'));
}

#[test]
fn an_update_ending_and_another_beginning_in_one_read_draws_the_first() {
    let mut h = sync_harness();
    h.state.pane_output(P0, &[BSU, b"a"].concat());
    h.clock.advance(Duration::from_millis(100));
    assert_eq!(
        drawn_after(&mut h, &[ESU, BSU, b"\rb"]),
        (true, 'a'),
        "the finished update is drawn"
    );
    assert!(
        !redrawn_after(&mut h, 60),
        "the new update has its own 150 ms"
    );
    assert_eq!(first_cell(&h), 'a');
}
