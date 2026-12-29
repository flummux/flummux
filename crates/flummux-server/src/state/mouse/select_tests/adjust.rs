//! Drags that begin on a selection.

use flummux_protocol::Size;

use super::{
    DRAG, PRESS, at, buffers, click, copy_after, copying, copying_history_after, cursor_row, drag,
    later, mouse, newest, offset,
};
use crate::copy::Pos;
use crate::model::ClientId;
use crate::state::harness::{Harness, P0, side_by_side, viewed_by_largest};
use crate::testing::config_from;

/// `%0` showing `hello world`, in copy mode under `keys` with columns 1 to
/// 9 selected, the cursor on column 9.
fn hello_world_selected(keys: &str) -> Harness {
    let (mut h, _rx) = side_by_side();
    let config = format!("[options]\nmouse = true\nmode-keys = \"{keys}\"");
    h.state.apply_config(config_from(&config));
    h.state.pane_output(P0, b"hello world");
    let mut steps = vec!["history-top", "cursor-right", "begin-selection"];
    steps.extend(["cursor-right"; 8]);
    copy_after(&mut h, &steps);
    h
}

#[test]
fn a_drag_on_a_selection_adjusts_it_and_the_release_copies_it() {
    for (keys, end, start, fresh) in [
        ("vi", "ello wor", "lo worl", "he"),
        ("emacs", "ello wo", "lo wor", "h"),
    ] {
        for (from, to, want) in [(9, 8, end), (1, 3, start), (0, 1, fresh)] {
            let mut h = hello_world_selected(keys);
            drag(&mut h, (from, 0), &[(to, 0)]);
            assert_eq!(newest(&h).as_deref(), Some(want), "{keys}, {from}");
            assert!(!copying(&h, 0));
        }
    }
}

/// The anchor of the selection on `%0`.
fn anchor(h: &Harness) -> Pos {
    h.pane(0).copy.as_ref().unwrap().selection().unwrap().anchor
}

#[test]
fn a_drag_adjusts_the_end_on_show_of_a_selection_that_began_out_of_view() {
    let mut h = copying_history_after(&["history-top", "begin-selection", "history-bottom"]);
    mouse(&mut h, PRESS, 0, 5);
    mouse(&mut h, DRAG, 0, 6);
    assert_eq!(anchor(&h), Pos { line: 0, col: 0 });
    assert_eq!(cursor_row(&h), 6);
}

#[test]
fn the_edge_scroll_moves_the_end_a_drag_took_hold_of() {
    let steps = ["top-line", "cursor-down", "begin-selection", "cursor-down"];
    let mut h = copying_history_after(&steps);
    let end = h.pane(0).copy.as_ref().unwrap().cursor();
    mouse(&mut h, PRESS, 0, 1);
    mouse(&mut h, DRAG, 0, 0);
    later(&mut h, 50);
    assert_eq!(offset(&h), 2);
    assert_eq!((anchor(&h), cursor_row(&h)), (end, 0));
}

#[test]
fn a_waiting_copy_takes_the_word_as_another_viewer_adjusted_it() {
    let (mut h, _outboxes) = viewed_by_largest([Size::new(80, 24), Size::new(80, 24)]);
    h.settle();
    h.state.pane_output(P0, b"hello world");
    h.state.render_dirty();
    click(&mut h, 7, 0);
    click(&mut h, 7, 0);
    h.state.mouse(ClientId(2), at(PRESS, 6, 0));
    h.state.mouse(ClientId(2), at(DRAG, 8, 0));
    later(&mut h, 300);
    assert_eq!(newest(&h).as_deref(), Some("rld"));
    assert_eq!(buffers(&h), 1);
    assert!(!copying(&h, 0));
}
