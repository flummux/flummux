//! Mouse events placed with a frame of a window that is no longer the
//! session's active one: another client switched the window while this
//! client's frame of the new one waited in its outbox.

use flummux_protocol::Size;

use super::{DRAG, PRESS, RELEASE, buffers, later, mouse, newest, nothing, offset, wants_mouse};
use crate::command::{Axis, Command, WindowTarget};
use crate::keys::{Button, MouseKind};
use crate::model::{Clicks, ClientId, Grab, PaneId, SessionId, WindowId};
use crate::outbox::{self, OutboxReceiver};
use crate::state::harness::{Harness, P0, P1, P2, P3, drain, human};

/// Clients 1 and 2 (80x24) on session `a`, whose window `@0` holds `%0`
/// (columns 0 to 39, active) and `%1` (41 to 79) and whose window `@1`,
/// not on show, holds `%2` (active) and `%3` the same way. Client 1's
/// outbox keeps only the latest frame, and its first frame is still
/// waiting there.
fn two_windows() -> (Harness, [OutboxReceiver; 2]) {
    let mut h = Harness::safe();
    let (tx, one) = outbox::channel(8);
    h.state.add_client(ClientId(1), tx, Size::new(80, 24));
    let two = h.client(2, 80, 24);
    h.create(Some("a"));
    h.attach(1, Some("a")).unwrap();
    h.attach(2, Some("a")).unwrap();
    h.split(0, Axis::LeftRight, false);
    h.new_window(0, false);
    h.split(2, Axis::LeftRight, false);
    h.settle();
    h.state.render_dirty();
    (h, [one, two])
}

/// [`two_windows`] once client 1 has taken its first frame, with the
/// programs in `panes` asking for the mouse.
fn frame_taken(panes: &[PaneId]) -> (Harness, [OutboxReceiver; 2]) {
    let (mut h, [mut one, two]) = two_windows();
    drain(&mut one);
    for &pane in panes {
        wants_mouse(&mut h, pane);
    }
    (h, [one, two])
}

/// Client 2 runs `cmd`, which changes session `a`'s active window; client
/// 1's frame of the new one waits in its outbox.
fn switched_by_client_2(h: &mut Harness, cmd: Command) {
    h.run(human(2), cmd).unwrap();
    h.state.render_dirty();
    assert!(h.state.clients[&ClientId(1)].tx.frame_waiting());
}

/// Client 2 switches session `a` to `@1`.
fn select_1() -> Command {
    Command::SelectWindow {
        session: SessionId(0),
        target: WindowTarget::Id(WindowId(1)),
    }
}

/// Client 2's `break-pane` of `pane` out of `@0` into a new window that
/// becomes the active one.
fn break_out(pane: PaneId) -> Command {
    Command::BreakPane { pane, focus: true }
}

#[test]
fn a_click_placed_with_a_frame_of_another_window_is_dropped() {
    let (mut h, [mut one, _two]) = frame_taken(&[P3]);
    switched_by_client_2(&mut h, select_1());
    mouse(&mut h, PRESS, 50, 5);
    mouse(&mut h, RELEASE, 50, 5);
    assert_eq!(h.focus_of(2), (P2, None), "nothing is focused");
    assert_eq!(
        (h.typed(2), h.typed(3)),
        (nothing(), nothing()),
        "no program hears it"
    );
    drain(&mut one);
    mouse(&mut h, PRESS, 50, 5);
    assert_eq!(
        h.focus_of(2),
        (P3, Some(P2)),
        "the frame of @1 is taken: the click acts"
    );
    assert_eq!(h.typed(3), [b"\x1b[<0;10;6M".to_vec()]);
}

#[test]
fn a_client_that_has_taken_no_frame_has_its_click_placed_as_before() {
    let (mut h, _outboxes) = two_windows();
    assert!(h.state.clients[&ClientId(1)].tx.frame_waiting());
    mouse(&mut h, PRESS, 50, 5);
    assert_eq!(h.focus_of(0), (P1, Some(P0)));
}

#[test]
fn a_wheel_turn_placed_with_a_frame_of_another_window_scrolls_nothing() {
    let (mut h, [mut one, _two]) = frame_taken(&[]);
    h.print_lines(3, 60);
    switched_by_client_2(&mut h, select_1());
    mouse(&mut h, MouseKind::WheelUp, 50, 5);
    assert_eq!(h.pane(3).screen.scroll_position().0, 0);
    drain(&mut one);
    mouse(&mut h, MouseKind::WheelUp, 50, 5);
    assert_eq!(
        h.pane(3).screen.scroll_position().0,
        3,
        "once the frame is taken, it scrolls"
    );
}

/// Client 1's held button and run of clicks.
fn gesture(h: &Harness) -> (Option<Grab>, Option<Clicks>) {
    let entry = &h.state.clients[&ClientId(1)];
    (entry.grab, entry.clicks)
}

/// Client 2 switches to `@1` while client 1 holds the left button; client 1
/// then drags to column 55 of row 5 and releases there before taking the
/// frame of `@1`. Returns client 1's grab right after the switch, and
/// asserts the dropped drag leaves it as it was and the release leaves no
/// grab and no run of clicks.
fn switch_mid_drag(h: &mut Harness) -> Option<Grab> {
    switched_by_client_2(h, select_1());
    let held = gesture(h).0;
    mouse(h, DRAG, 55, 5);
    assert_eq!(gesture(h).0, held, "a dropped drag leaves the grab alone");
    mouse(h, RELEASE, 55, 5);
    assert_eq!(gesture(h), (None, None), "no gesture state is left behind");
    held
}

#[test]
fn a_program_grab_whose_pane_moved_to_the_new_window_drops_its_drag_and_hears_its_release() {
    let (mut h, [_one, _two]) = frame_taken(&[P1]);
    mouse(&mut h, PRESS, 50, 5);
    assert_eq!(h.typed(1), [b"\x1b[<0;10;6M".to_vec()]);
    switched_by_client_2(&mut h, break_out(P1));
    let held = gesture(&h).0;
    assert!(matches!(held, Some(Grab::Program { .. })), "{held:?}");
    mouse(&mut h, DRAG, 55, 5);
    assert_eq!(
        h.typed(1),
        nothing(),
        "a drag at a stale position is dropped"
    );
    assert_eq!(gesture(&h).0, held, "and leaves the grab to its release");
    mouse(&mut h, RELEASE, 55, 5);
    assert_eq!(
        h.typed(1),
        [b"\x1b[<0;56;6m".to_vec()],
        "the program that heard the press hears its release"
    );
    assert_eq!(gesture(&h), (None, None));
}

#[test]
fn a_selecting_drag_whose_pane_moved_to_the_new_window_copies_what_it_selected() {
    let (mut h, [_one, _two]) = frame_taken(&[]);
    h.state.pane_output(P0, b"hello world");
    mouse(&mut h, PRESS, 0, 0);
    mouse(&mut h, DRAG, 4, 0);
    switched_by_client_2(&mut h, break_out(P0));
    mouse(&mut h, DRAG, 10, 0);
    mouse(&mut h, RELEASE, 10, 0);
    assert_eq!(
        newest(&h).as_deref(),
        Some("hell"),
        "the stale drag moved nothing and the release copied"
    );
    assert_eq!(gesture(&h), (None, None));
}

#[test]
fn a_program_drag_cut_off_by_a_window_switch_leaves_no_gesture_and_hears_nothing_more() {
    let (mut h, [_one, _two]) = frame_taken(&[P1, P3]);
    mouse(&mut h, PRESS, 50, 5);
    assert_eq!(h.typed(1), [b"\x1b[<0;10;6M".to_vec()]);
    assert_eq!(
        switch_mid_drag(&mut h),
        None,
        "the switch hid %1, which ended the grab"
    );
    assert_eq!((h.typed(1), h.typed(3)), (nothing(), nothing()));
}

#[test]
fn a_selecting_drag_cut_off_by_a_window_switch_leaves_no_gesture_and_copies_nothing() {
    let (mut h, [_one, _two]) = frame_taken(&[]);
    mouse(&mut h, PRESS, 5, 5);
    mouse(&mut h, DRAG, 8, 5);
    assert_eq!(
        switch_mid_drag(&mut h),
        None,
        "the switch hid %0, which ended the drag"
    );
    assert_eq!(buffers(&h), 0);
}

#[test]
fn a_border_drag_cut_off_by_a_window_switch_drops_its_drag_and_ends_with_its_release() {
    let (mut h, [mut one, _two]) = frame_taken(&[]);
    mouse(&mut h, PRESS, 40, 5);
    let held = switch_mid_drag(&mut h);
    assert!(
        matches!(held, Some(Grab::Border { .. })),
        "a border drag has no pane for the switch to hide: {held:?}"
    );
    drain(&mut one);
    wants_mouse(&mut h, P3);
    mouse(&mut h, MouseKind::Press(Button::Right), 50, 5);
    assert_eq!(
        h.typed(3),
        [b"\x1b[<2;10;6M".to_vec()],
        "no border drag left behind ignores the press"
    );
}

/// Client 1 presses on row 10 of `%0`, which has 60 lines printed, and
/// drags to its top row, which scrolls a line up and arms the edge
/// scroll; client 2 then breaks `%0` out into a new window, and client
/// 1's drag back to row 10 is dropped.
fn edge_scroll_cut_off_by_break_pane() -> (Harness, [OutboxReceiver; 2]) {
    let (mut h, outboxes) = frame_taken(&[]);
    h.print_lines(0, 60);
    mouse(&mut h, PRESS, 0, 10);
    mouse(&mut h, DRAG, 0, 0);
    assert_eq!(offset(&h), 1);
    assert!(h.state.mouse_deadline().is_some());
    switched_by_client_2(&mut h, break_out(P0));
    mouse(&mut h, DRAG, 0, 10);
    (h, outboxes)
}

/// What client 1's release copies after [`edge_scroll_cut_off_by_break_pane`],
/// with the clock moved on `ms` milliseconds first.
fn released_after(ms: u64) -> String {
    let (mut h, _outboxes) = edge_scroll_cut_off_by_break_pane();
    later(&mut h, ms);
    assert_eq!(offset(&h), 1, "the edge scroll scrolled nothing more");
    assert_eq!(h.state.mouse_deadline(), None);
    assert!(matches!(gesture(&h).0, Some(Grab::Select(_))));
    mouse(&mut h, RELEASE, 0, 10);
    assert_eq!(gesture(&h), (None, None));
    newest(&h).unwrap()
}

#[test]
fn a_stale_frame_stops_the_edge_scroll_and_the_release_copies_the_selection_as_it_stood() {
    let text = released_after(50);
    assert_eq!(text, released_after(0), "the timer moved nothing");
    assert_eq!(
        text.lines().count(),
        11,
        "two lines fewer than two more steps copy: {text:?}"
    );
}

#[test]
fn the_edge_scroll_resumes_with_a_drag_once_the_new_frame_is_taken() {
    let (mut h, [mut one, _two]) = edge_scroll_cut_off_by_break_pane();
    drain(&mut one);
    later(&mut h, 50);
    assert_eq!(offset(&h), 1, "the saved pointer is not placed again");
    mouse(&mut h, DRAG, 0, 0);
    assert_eq!(offset(&h), 2, "a fresh report on the edge scrolls");
    later(&mut h, 50);
    assert_eq!(offset(&h), 3, "and so does the timer again");
}
