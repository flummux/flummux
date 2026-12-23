//! Tests of the mouse in `choose-tree`.

use flummux_protocol::Size;

use super::{active_window, choose, selected, trees, under_a_tree};
use crate::command::Axis;
use crate::floating::ANSWER_GUARD;
use crate::floating::tests::{Y, float};
use crate::model::{ClientId, PaneId, WindowId};
use crate::outbox::OutboxReceiver;
use crate::state::harness::{Harness, INPUT_BACKLOG, human};
use crate::testing::config_from;

const MOUSE_ON: &str = "[options]\nmouse = true\n";
const WHEEL_UP: u16 = 64;
const WHEEL_DOWN: u16 = 65;
const LEFT: u16 = 0;
/// The row of the terminal, from 1, that holds the first line of a tree
/// that starts on its top row.
const FIRST_LINE: u16 = 2;
/// What was typed when nothing was.
const NOTHING: [Vec<u8>; 0] = [];

/// Client 1 of [`under_a_tree`] with the mouse on, and the status bar on
/// the bottom row.
fn pointing() -> (Harness, OutboxReceiver) {
    under_a_tree(config_from(MOUSE_ON))
}

/// Has client 1's terminal report `button` at `col` and `row`, counted from
/// 1: a turn of the wheel, or a press and its release.
fn report(h: &mut Harness, button: u16, col: u16, row: u16) {
    h.input(1, format!("\x1b[<{button};{col};{row}M").as_bytes());
    if button < WHEEL_UP {
        h.input(1, format!("\x1b[<{button};{col};{row}m").as_bytes());
    }
}

/// Asserts that a click on line 4 and a turn of the wheel leave client 1's
/// tree on `line`, and that no pane is told of them, `%0` under the pointer
/// having asked for the mouse.
fn assert_mouse_moves_nothing(h: &mut Harness, line: usize, why: &str) {
    h.state.pane_output(PaneId(0), b"\x1b[?1002h\x1b[?1006h");
    for (button, row) in [
        (LEFT, FIRST_LINE + 4),
        (WHEEL_DOWN, FIRST_LINE),
        (WHEEL_UP, 12),
    ] {
        report(h, button, 5, row);
        assert_eq!(selected(h), line, "{why}: {button} on {row}");
    }
    for pane in 0..3 {
        assert_eq!(h.typed(pane), NOTHING, "{why}: %{pane}");
    }
}

#[test]
fn the_wheel_moves_the_selection_a_line_and_stops_at_the_ends() {
    let (mut h, _rx) = pointing();
    for (button, turns, line) in [
        (WHEEL_DOWN, 1, 3),
        (WHEEL_DOWN, 9, 5),
        (WHEEL_UP, 1, 4),
        (WHEEL_UP, 9, 0),
    ] {
        for _ in 0..turns {
            report(&mut h, button, 40, 12);
        }
        assert_eq!(selected(&mut h), line, "{turns} of {button}");
    }
}

#[test]
fn the_wheel_scrolls_a_tree_longer_than_the_screen() {
    let (mut h, _rx) = pointing();
    h.resize(1, Size::new(80, 6)).unwrap();
    assert_eq!(selected(&mut h), 2, "the last of the 3 lines on screen");
    let first = h.frame_row(1, 1);
    report(&mut h, WHEEL_DOWN, 40, 3);
    assert_eq!(selected(&mut h), 3);
    assert_ne!(h.frame_row(1, 1), first, "the lines moved up");
    report(&mut h, LEFT, 5, FIRST_LINE);
    assert_eq!(selected(&mut h), 1, "the line on the top row now");
}

#[test]
fn a_click_selects_the_line_under_it_and_never_chooses() {
    let (mut h, _rx) = pointing();
    for line in [4, 1, 1, 1] {
        report(&mut h, LEFT, 5, FIRST_LINE + line);
        assert_eq!(selected(&mut h), usize::from(line));
    }
    assert_eq!(trees(&h), 1, "a double click only selects");
    assert_eq!(active_window(&h), WindowId(0));
}

#[test]
fn a_click_on_the_frame_or_below_the_last_line_does_nothing() {
    let (mut h, _rx) = pointing();
    let line = FIRST_LINE + 1;
    for (col, row) in [(5, 1), (1, line), (80, line), (5, FIRST_LINE + 6), (5, 23)] {
        report(&mut h, LEFT, col, row);
        assert_eq!(selected(&mut h), 2, "column {col} of row {row}");
    }
}

#[test]
fn only_the_left_button_and_the_upright_wheel_act_on_a_tree() {
    let (mut h, _rx) = pointing();
    for button in [1, 2, 128, 66, 67, 32, 35] {
        report(&mut h, button, 5, FIRST_LINE + 4);
        assert_eq!(selected(&mut h), 2, "{button}");
    }
}

#[test]
fn with_the_mouse_off_a_tree_swallows_it_and_does_nothing() {
    let (mut h, _rx) = under_a_tree(config_from("[options]\nmouse = false\n"));
    let client = h.state.clients.get_mut(&ClientId(1)).unwrap();
    client.keys.expect_mouse();
    assert_mouse_moves_nothing(&mut h, 2, "off");
}

#[test]
fn the_mouse_does_nothing_in_a_tree_while_a_box_over_it_has_the_keys() {
    let (mut h, _rx) = pointing();
    h.state.open_float(ClientId(1), float("ok?", &[Y], None));
    assert_mouse_moves_nothing(&mut h, 2, "a prompt");
    let (mut h, _rx) = pointing();
    h.state
        .display_lasting(ClientId(1), "warning: x".into())
        .unwrap();
    assert_mouse_moves_nothing(&mut h, 2, "a warning");
    h.input(1, b"x");
    report(&mut h, LEFT, 5, FIRST_LINE + 4);
    assert_eq!(selected(&mut h), 4, "the warning is gone");
}

#[test]
fn the_mouse_moves_the_selection_while_a_trees_keys_pause() {
    let (mut h, _rx) = pointing();
    h.state.open_float(ClientId(1), float("ok?", &[Y], None));
    h.clock.advance(ANSWER_GUARD);
    h.input(1, b"y");
    h.input(1, b"k");
    assert_eq!(selected(&mut h), 2, "keys pause");
    report(&mut h, LEFT, 5, FIRST_LINE + 4);
    assert_eq!(selected(&mut h), 4, "a click");
    report(&mut h, WHEEL_DOWN, 5, FIRST_LINE);
    assert_eq!(selected(&mut h), 5, "the wheel");
}

#[test]
fn a_passing_message_leaves_a_tree_the_mouse() {
    let (mut h, _rx) = pointing();
    h.show_message(1, "hi");
    let panels = h.state.clients[&ClientId(1)].boxes.panels().count();
    assert_eq!(panels, 2, "the message is in a box over the tree");
    report(&mut h, LEFT, 5, FIRST_LINE + 4);
    report(&mut h, WHEEL_DOWN, 5, 12);
    assert_eq!(selected(&mut h), 5);
}

/// Client 1 of [`pointing`] with the bar at `position`, which reads
/// `[a] 0:w* 1:w`.
fn beside_a_bar(position: &str) -> (Harness, OutboxReceiver) {
    let look = "window-status-format = \"#I:w\"\nwindow-status-current-format = \"#I:w*\"\n";
    let bar = format!("status-position = \"{position}\"\n");
    under_a_tree(config_from(&format!("{MOUSE_ON}{bar}{look}")))
}

#[test]
fn the_bar_keeps_its_mouse_beside_a_tree() {
    for (position, bar_row, first_line) in [("top", 1, 3), ("bottom", 24, 2)] {
        let (mut h, _rx) = beside_a_bar(position);
        report(&mut h, LEFT, 5, first_line + 4);
        assert_eq!(selected(&mut h), 4, "{position}: under the bar's shift");
        report(&mut h, LEFT, 11, bar_row);
        assert_eq!(active_window(&h), WindowId(1), "{position}");
        h.state.render_dirty();
        report(&mut h, WHEEL_UP, 11, bar_row);
        assert_eq!(active_window(&h), WindowId(0), "{position}");
        assert_eq!((trees(&h), selected(&mut h)), (1, 4), "{position}");
    }
}

#[test]
fn a_tree_ends_the_press_a_program_heard_so_it_hears_no_release() {
    let config = config_from(MOUSE_ON);
    let (mut h, _rx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24));
    h.split(0, Axis::LeftRight, false);
    h.state.pane_output(PaneId(0), b"\x1b[?1002h\x1b[?1006h");
    h.state.render_dirty();
    h.input(1, b"\x1b[<0;5;6M");
    assert_eq!(h.typed(0), [b"\x1b[<0;5;6M".to_vec()]);
    choose(&mut h, human(1)).unwrap();
    assert!(h.state.clients[&ClientId(1)].grab.is_none());
    h.input(1, b"\x1b[<32;6;6M\x1b[<0;6;6m");
    h.input(1, b"q");
    h.input(1, b"\x1b[<0;6;6m");
    assert_eq!(h.typed(0), NOTHING, "the gesture ended with the tree");
}
