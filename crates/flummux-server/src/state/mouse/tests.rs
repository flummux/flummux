use flummux_protocol::ServerMessage;
use tokio::sync::mpsc;

use super::super::harness::{Harness, P0, P1, WindowId, human};
use super::*;
use crate::command::Axis;
use crate::model::ClientId;
use crate::testing::config_from;

const CLIENT: ClientId = ClientId(1);
/// What a program says to ask for button-event tracking in SGR form.
const PRESS: MouseKind = MouseKind::Press(Button::Left);
const RELEASE: MouseKind = MouseKind::Release(Button::Left);
const DRAG: MouseKind = MouseKind::Drag(Button::Left);
/// What was typed when nothing was.
fn nothing() -> Vec<Vec<u8>> {
    Vec::new()
}

const WANTS_MOUSE: &[u8] = b"\x1b[?1002h\x1b[?1006h";

/// Client 1 looking at `%0` (columns 0 to 39, active) and `%1` (columns 41
/// to 79) with a border on column 40.
fn side_by_side() -> (Harness, mpsc::Receiver<ServerMessage>) {
    let (h, rx) = Harness::viewing_split(&[(0, Axis::LeftRight, false)]);
    h.requests(0);
    h.requests(1);
    (h, rx)
}

fn event(kind: MouseKind, col: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind,
        col,
        row,
        mods: Mods::default(),
    }
}

impl Harness {
    fn mouse(&mut self, kind: MouseKind, col: u16, row: u16) {
        self.state.mouse(CLIENT, event(kind, col, row));
    }

    fn zoom(&mut self) {
        let window = WindowId(0);
        self.run(human(1), Command::ZoomPane { window }).unwrap();
    }

    fn wants_mouse(&mut self, pane: PaneId) {
        self.state.pane_output(pane, WANTS_MOUSE);
    }

    /// How many columns `%0` has.
    fn width_of_first(&self) -> u16 {
        self.window_of(0).layout.rect_of(P0).unwrap().cols
    }
}

#[test]
fn click_selects_pane() {
    let (mut h, _rx) = side_by_side();
    h.mouse(PRESS, 50, 5);
    assert_eq!(h.focus_of(0), (P1, Some(P0)));
    h.mouse(RELEASE, 50, 5);
    h.mouse(PRESS, 10, 5);
    assert_eq!(h.focus_of(0), (P0, Some(P1)));
}

#[test]
fn click_on_the_active_pane_changes_nothing() {
    let (mut h, _rx) = side_by_side();
    h.mouse(PRESS, 10, 5);
    assert_eq!(h.focus_of(0), (P0, None));
}

#[test]
fn only_the_left_button_selects() {
    let (mut h, _rx) = side_by_side();
    h.mouse(MouseKind::Press(Button::Right), 50, 5);
    assert_eq!(h.focus_of(0), (P0, None));
}

#[test]
fn click_forwarded_when_app_wants_mouse() {
    let (mut h, _rx) = side_by_side();
    h.wants_mouse(P1);
    h.mouse(PRESS, 50, 5);
    assert_eq!(h.typed(1), [b"\x1b[<0;10;6M".to_vec()]);
    h.mouse(RELEASE, 50, 5);
    assert_eq!(h.typed(1), [b"\x1b[<0;10;6m".to_vec()]);
    assert_eq!(h.typed(0), nothing());
}

#[test]
fn click_not_forwarded_when_app_does_not() {
    let (mut h, _rx) = side_by_side();
    h.mouse(PRESS, 50, 5);
    h.mouse(RELEASE, 50, 5);
    assert_eq!(h.typed(1), nothing());
    assert_eq!(h.focus_of(0).0, P1, "the click still focused the pane");
}

#[test]
fn a_drag_that_leaves_the_pane_still_reaches_it_clamped() {
    let (mut h, _rx) = side_by_side();
    h.wants_mouse(P1);
    h.mouse(PRESS, 50, 5);
    h.typed(1);
    h.mouse(DRAG, 5, 30);
    assert_eq!(h.typed(1), [b"\x1b[<32;1;24M".to_vec()]);
    h.mouse(RELEASE, 5, 30);
    assert_eq!(h.typed(1), [b"\x1b[<0;1;24m".to_vec()]);
    assert_eq!(h.typed(0), nothing());
}

#[test]
fn drags_without_a_press_go_nowhere() {
    let (mut h, _rx) = side_by_side();
    h.wants_mouse(P1);
    h.mouse(DRAG, 50, 5);
    h.mouse(RELEASE, 50, 5);
    assert_eq!(h.typed(1), nothing());
}

#[test]
fn wheel_goes_to_the_program_under_the_pointer_if_it_wants_the_mouse() {
    let (mut h, _rx) = side_by_side();
    h.mouse(MouseKind::WheelUp, 50, 5);
    assert_eq!(h.typed(1), nothing());
    h.wants_mouse(P1);
    h.mouse(MouseKind::WheelDown, 50, 5);
    assert_eq!(h.typed(1), [b"\x1b[<65;10;6M".to_vec()]);
    assert_eq!(h.focus_of(0).0, P0, "the wheel does not focus");
    h.mouse(MouseKind::WheelDown, 40, 5);
    assert_eq!(h.typed(1), nothing());
}

fn scrolled(h: &Harness, pane: u32) -> usize {
    h.pane(pane).screen.scroll_position().0
}

#[test]
fn wheel_scrolls_history_on_primary_screen() {
    let (mut h, _rx) = side_by_side();
    h.print_lines(1, 60);
    h.mouse(MouseKind::WheelUp, 50, 5);
    assert_eq!(scrolled(&h, 1), 3);
    h.mouse(MouseKind::WheelUp, 50, 5);
    assert_eq!(scrolled(&h, 1), 6);
    h.mouse(MouseKind::WheelDown, 50, 5);
    assert_eq!(scrolled(&h, 1), 3);
    assert_eq!(h.typed(1), nothing());
    assert_eq!(
        scrolled(&h, 0),
        0,
        "only the pane under the pointer scrolls"
    );
    assert_eq!(h.focus_of(0).0, P0, "the wheel does not focus");
}

#[test]
fn wheel_sends_arrows_on_alt_screen() {
    let (mut h, _rx) = side_by_side();
    h.print_lines(1, 60);
    h.state.pane_output(P1, b"\x1b[?1049h");
    h.mouse(MouseKind::WheelUp, 50, 5);
    assert_eq!(h.typed(1), [b"\x1b[A\x1b[A\x1b[A".to_vec()]);
    h.mouse(MouseKind::WheelDown, 50, 5);
    assert_eq!(h.typed(1), [b"\x1b[B\x1b[B\x1b[B".to_vec()]);
    h.state.pane_output(P1, b"\x1b[?1h");
    h.mouse(MouseKind::WheelUp, 50, 5);
    assert_eq!(h.typed(1), [b"\x1bOA\x1bOA\x1bOA".to_vec()]);
    assert_eq!(scrolled(&h, 1), 0);
}

#[test]
fn wheel_forwarded_when_app_wants_mouse() {
    let (mut h, _rx) = side_by_side();
    h.print_lines(1, 60);
    h.wants_mouse(P1);
    h.mouse(MouseKind::WheelUp, 50, 5);
    assert_eq!(h.typed(1), [b"\x1b[<64;10;6M".to_vec()]);
    assert_eq!(scrolled(&h, 1), 0, "the app scrolls, not flummux");
}

#[test]
fn drag_border_resizes() {
    let (mut h, _rx) = side_by_side();
    assert_eq!(h.width_of_first(), 40);
    h.mouse(PRESS, 40, 5);
    h.mouse(DRAG, 50, 5);
    assert_eq!(h.width_of_first(), 50);
    h.mouse(DRAG, 20, 9);
    assert_eq!(h.width_of_first(), 20);
    assert_eq!(h.focus_of(0), (P0, None), "dragging does not focus");
    assert_eq!(h.typed(0).len() + h.typed(1).len(), 0);
}

#[test]
fn release_ends_drag() {
    let (mut h, _rx) = side_by_side();
    h.mouse(PRESS, 40, 5);
    h.mouse(DRAG, 50, 5);
    h.mouse(RELEASE, 50, 5);
    h.mouse(DRAG, 60, 5);
    assert_eq!(h.width_of_first(), 50);
}

#[test]
fn a_border_between_stacked_panes_drags_vertically() {
    let (mut h, _rx) = Harness::viewing_split(&[(0, Axis::TopBottom, false)]);
    let height = |h: &Harness| h.window_of(0).layout.rect_of(P0).unwrap().rows;
    assert_eq!(height(&h), 12);
    h.mouse(PRESS, 7, 12);
    h.mouse(DRAG, 7, 18);
    assert_eq!(height(&h), 18);
}

#[test]
fn an_inner_border_moves_instead_of_the_outer_one() {
    let (mut h, _rx) = Harness::viewing_split(&[(0, Axis::LeftRight, false)]);
    h.split(0, Axis::LeftRight, false);
    let rects = h.window_of(0).layout.rects();
    let width = |h: &Harness, pane: PaneId| h.window_of(0).layout.rect_of(pane).unwrap().cols;
    assert_eq!(rects.len(), 3);
    let (inner, outer) = (PaneId(2), P1);
    assert_eq!(width(&h, P0), 20);
    assert_eq!(width(&h, inner), 19);
    h.mouse(PRESS, 20, 5);
    h.mouse(DRAG, 30, 5);
    assert_eq!(width(&h, P0), 30);
    assert_eq!(width(&h, inner), 9);
    assert_eq!(width(&h, outer), 39);
}

#[test]
fn only_the_left_button_drags_a_border() {
    let (mut h, _rx) = side_by_side();
    h.mouse(MouseKind::Press(Button::Right), 40, 5);
    h.mouse(MouseKind::Drag(Button::Right), 50, 5);
    assert_eq!(h.width_of_first(), 40);
}

/// Drags to column 55 and checks the hidden panes were not resized and the
/// window is still zoomed.
fn assert_zoomed_drag_resizes_nothing(h: &mut Harness) {
    h.mouse(DRAG, 55, 5);
    assert!(h.window_of(0).zoomed, "no resize of hidden panes");
    assert_eq!(h.width_of_first(), 40);
}

#[test]
fn click_on_zoomed_window_hits_only_the_zoomed_pane() {
    let (mut h, _rx) = side_by_side();
    h.wants_mouse(P1);
    h.zoom();
    assert!(h.window_of(0).zoomed);
    h.mouse(PRESS, 60, 5);
    assert_eq!(h.focus_of(0), (P0, None), "the hidden pane was not hit");
    assert!(h.window_of(0).zoomed, "a click does not unzoom");
    assert_eq!(h.typed(1), nothing());
    h.mouse(RELEASE, 60, 5);
    h.mouse(PRESS, 40, 5);
    assert_zoomed_drag_resizes_nothing(&mut h);
}

#[test]
fn zooming_ends_a_border_drag() {
    let (mut h, _rx) = side_by_side();
    h.mouse(PRESS, 40, 5);
    h.zoom();
    assert_zoomed_drag_resizes_nothing(&mut h);
}

#[test]
fn a_pane_that_goes_away_mid_drag_ends_it_without_panicking() {
    let (mut h, _rx) = side_by_side();
    h.mouse(PRESS, 40, 5);
    h.run(human(1), Command::KillPane { pane: P0 }).unwrap();
    h.mouse(DRAG, 50, 5);
    h.mouse(RELEASE, 50, 5);
    h.wants_mouse(P1);
    h.mouse(PRESS, 10, 5);
    h.mouse(DRAG, 60, 5);
    h.mouse(RELEASE, 60, 5);
    assert!(h.window_of(1).layout.rect_of(P1).is_some());
}

#[test]
fn events_outside_any_pane_or_before_attaching_are_ignored() {
    let (mut h, _rx) = side_by_side();
    h.mouse(PRESS, 200, 100);
    h.mouse(RELEASE, 200, 100);
    h.state.mouse(ClientId(9), event(MouseKind::WheelUp, 0, 0));
    assert_eq!(h.typed(0), nothing());
    assert_eq!(h.typed(1), nothing());
    assert_eq!(h.focus_of(0), (P0, None));
}

#[test]
fn an_empty_pane_takes_no_coordinates() {
    let empty = Rect {
        col: 3,
        row: 3,
        cols: 0,
        rows: 0,
    };
    assert_eq!(within(empty, &event(MouseKind::WheelUp, 3, 3)), None);
}

#[test]
fn a_reload_that_keeps_the_mouse_on_keeps_a_border_drag() {
    let (mut h, _rx) = side_by_side();
    h.mouse(PRESS, 40, 5);
    h.state
        .apply_config(config_from("[options]\nmouse = true\n"));
    h.mouse(DRAG, 50, 5);
    assert_eq!(h.width_of_first(), 50);
}

#[test]
fn a_reload_that_turns_the_mouse_off_ends_a_drag() {
    let (mut h, _rx) = side_by_side();
    h.mouse(PRESS, 40, 5);
    h.state
        .apply_config(config_from("[options]\nmouse = false\n"));
    h.mouse(DRAG, 50, 5);
    assert_eq!(h.width_of_first(), 40);
}

#[test]
fn forwarded_mouse_reports_do_not_return_a_scrolled_pane_to_live_output() {
    let (mut h, _rx) = side_by_side();
    h.print_lines(1, 60);
    h.run(human(1), Command::ScrollPane { pane: P1, lines: 5 })
        .unwrap();
    h.wants_mouse(P1);
    h.mouse(PRESS, 50, 5);
    assert_eq!(h.typed(1).len(), 1);
    assert_eq!(scrolled(&h, 1), 5);
}
