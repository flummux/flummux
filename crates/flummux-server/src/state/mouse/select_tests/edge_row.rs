//! Drags on the top or bottom row of the part of a pane the client shows:
//! which reports scroll copy mode and which only select along the row.

use flummux_config::StatusPosition;
use flummux_protocol::Size;

use super::{
    DRAG, PRESS, RELEASE, at, copying_history_after, cursor_row, drag_from_row_10_to, enter, later,
    mouse, newest, offset, panned_down, with_history,
};
use crate::command::Command;
use crate::model::ClientId;
use crate::state::harness::{Harness, INPUT_BACKLOG, P0, drain, human};
use crate::testing::config_from;

/// [`with_history`] under `mode-keys = keys`, the mouse still on.
fn with_history_under(keys: &str) -> Harness {
    let mut h = with_history();
    let config = format!("[options]\nmouse = true\nmode-keys = \"{keys}\"\n");
    h.state.apply_config(config_from(&config));
    h
}

/// Presses at column 0 of row `row` of `%0` and drags along it to column
/// 2, with 50 ms after each report, and asserts nothing scrolled.
fn drag_along(h: &mut Harness, row: u16) {
    let before = h.pane(0).copy.as_ref().map_or(0, |_| offset(h));
    mouse(h, PRESS, 0, row);
    for col in [1, 2] {
        mouse(h, DRAG, col, row);
        later(h, 50);
        assert_eq!(offset(h), before, "column {col}");
        assert_eq!(h.state.mouse_deadline(), None);
    }
    mouse(h, RELEASE, 2, row);
}

#[test]
fn a_drag_along_the_top_row_selects_only_what_it_passed() {
    let mut h = with_history();
    drag_along(&mut h, 0);
    assert_eq!(newest(&h).as_deref(), Some("li"));
}

#[test]
fn a_drag_along_the_bottom_row_of_a_scrolled_view_selects_only_what_it_passed() {
    let mut h = copying_history_after(&["page-up", "page-up"]);
    drag_along(&mut h, 23);
    assert_eq!(newest(&h).as_deref(), Some("li"));
}

#[test]
fn a_drag_along_the_only_row_of_a_pane_selects_from_it() {
    let config = config_from("[options]\nmouse = true\n");
    let (mut h, _rx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 1));
    h.print_lines(0, 60);
    h.state.pane_output(P0, b"hello world");
    drag_along(&mut h, 0);
    assert_eq!(newest(&h).as_deref(), Some("he"));
}

#[test]
fn a_sideways_move_on_the_edge_row_stops_the_scroll_until_the_pointer_comes_back() {
    for keys in ["emacs", "vi"] {
        let mut h = with_history_under(keys);
        drag_from_row_10_to(&mut h, 0);
        later(&mut h, 50);
        assert_eq!(offset(&h), 2, "{keys}");
        mouse(&mut h, DRAG, 3, 0);
        assert_eq!(h.state.mouse_deadline(), None, "{keys}");
        later(&mut h, 50);
        assert_eq!(offset(&h), 2, "{keys}");
        mouse(&mut h, DRAG, 3, 1);
        mouse(&mut h, DRAG, 4, 0);
        assert_eq!(offset(&h), 3, "{keys}: the pointer came from another row");
    }
}

#[test]
fn a_repeated_report_neither_steps_stops_nor_starts_the_scroll() {
    let mut h = with_history();
    drag_from_row_10_to(&mut h, 0);
    later(&mut h, 25);
    mouse(&mut h, DRAG, 0, 0);
    assert_eq!(offset(&h), 1);
    later(&mut h, 25);
    assert_eq!(offset(&h), 2, "the pace is kept");
    mouse(&mut h, DRAG, 3, 0);
    mouse(&mut h, DRAG, 3, 0);
    assert_eq!(offset(&h), 2);
    assert_eq!(h.state.mouse_deadline(), None);
}

#[test]
fn a_first_report_on_the_pressed_cell_scrolls() {
    let mut h = with_history();
    mouse(&mut h, PRESS, 2, 0);
    mouse(&mut h, DRAG, 2, 0);
    assert_eq!(offset(&h), 1);
    assert!(h.state.mouse_deadline().is_some());
}

/// Drags on client 1 from row 10 to `row`, beyond `%0`'s bottom if `down`
/// or its top, then sideways there, and asserts the scroll goes on.
fn sideways_beyond_keeps_scrolling(h: &mut Harness, row: u16, down: bool) {
    let before = offset(h);
    let scrolled = |lines: usize| if down { before - lines } else { before + lines };
    drag_from_row_10_to(h, row);
    assert_eq!(offset(h), scrolled(1));
    mouse(h, DRAG, 5, row);
    assert_eq!(offset(h), scrolled(1), "the pace is kept");
    later(h, 50);
    assert_eq!(offset(h), scrolled(2));
}

#[test]
fn a_sideways_move_beyond_the_pane_keeps_scrolling() {
    let mut h = copying_history_after(&["page-up", "page-up"]);
    sideways_beyond_keeps_scrolling(&mut h, 40, true);
}

#[test]
fn a_sideways_move_on_the_status_bar_keeps_scrolling() {
    for (position, bar) in [(StatusPosition::Top, 0), (StatusPosition::Bottom, 23)] {
        let (mut h, mut rx) = Harness::viewing_options(|o| {
            o.mouse = true;
            o.status_position = position;
        });
        h.settle();
        h.print_lines(0, 90);
        h.run(human(1), enter(P0)).unwrap();
        let back = Command::ScrollPane {
            pane: P0,
            lines: 20,
        };
        h.run(human(1), back).unwrap();
        h.state.render_dirty();
        drain(&mut rx);
        sideways_beyond_keeps_scrolling(&mut h, bar, bar != 0);
    }
}

#[test]
fn a_drag_along_the_top_row_past_its_text_and_the_panes_side_does_not_scroll() {
    for keys in ["emacs", "vi"] {
        let mut h = with_history_under(keys);
        mouse(&mut h, PRESS, 2, 0);
        for col in [10, 39, 41, 45] {
            mouse(&mut h, DRAG, col, 0);
            assert_eq!(offset(&h), 0, "{keys}, column {col}");
        }
        assert_eq!(h.state.mouse_deadline(), None, "{keys}");
        mouse(&mut h, RELEASE, 45, 0);
        assert_eq!(newest(&h).as_deref(), Some("ne"), "{keys}");
    }
}

#[test]
fn a_drag_along_a_panned_clients_top_row_does_not_scroll_when_its_view_moves() {
    let (mut h, mut two) = panned_down(30);
    let client = ClientId(2);
    let seen = super::seen_by_2(&h);
    h.state.mouse(client, at(PRESS, 0, 0));
    h.state.mouse(client, at(DRAG, 1, 0));
    assert_eq!(cursor_row(&h), usize::from(seen.start));
    h.state.render_dirty();
    drain(&mut two);
    let moved = super::seen_by_2(&h);
    assert_ne!(moved, seen, "the view follows the cursor");
    h.state.mouse(client, at(DRAG, 2, 0));
    assert_eq!(cursor_row(&h), usize::from(moved.start));
    assert_eq!(h.state.mouse_deadline(), None);
}

#[test]
fn under_vi_keys_a_drag_along_the_top_row_selects_only_what_it_passed() {
    let mut h = with_history_under("vi");
    drag_along(&mut h, 0);
    assert_eq!(newest(&h).as_deref(), Some("lin"));
}
