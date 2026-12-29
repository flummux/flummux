//! Mouse gestures that select: who a gesture belongs to, drags that select
//! in copy mode and the copies they make.

use std::time::Duration;

use flummux_protocol::{ServerMessage, Size};

use super::super::buffers::tests::paste;
use super::super::harness::{
    Command, Harness, P0, P1, PaneId, WindowId, drain, human, panned, past_the_buffer_limit,
    respawn_restarted, side_by_side, viewed_by_largest,
};
use crate::command::{Axis, WindowTarget};
use crate::copy::CopyAction;
use crate::keys::{Button, Mods, MouseEvent, MouseKind};
use crate::model::{ClientId, SessionId};
use crate::outbox::OutboxReceiver;
use crate::testing::config_from;

const PRESS: MouseKind = MouseKind::Press(Button::Left);
const RELEASE: MouseKind = MouseKind::Release(Button::Left);
const DRAG: MouseKind = MouseKind::Drag(Button::Left);

/// What was typed when nothing was.
fn nothing() -> Vec<Vec<u8>> {
    Vec::new()
}

/// A mouse event of `kind` at `col`, `row` with no modifiers.
fn at(kind: MouseKind, col: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind,
        col,
        row,
        mods: Mods::default(),
    }
}

/// Client 1's mouse event of `kind` at `col`, `row`.
fn mouse(h: &mut Harness, kind: MouseKind, col: u16, row: u16) {
    h.state.mouse(ClientId(1), at(kind, col, row));
}

/// `copy-mode` on `pane`.
fn enter(pane: PaneId) -> Command {
    Command::EnterCopyMode {
        pane,
        page_up: false,
        exit_at_bottom: false,
    }
}

#[test]
fn a_program_that_heard_the_press_hears_the_release_after_copy_mode_begins() {
    let reports: [(Button, &[u8], &[u8]); 2] = [
        (Button::Left, b"\x1b[<0;10;6M", b"\x1b[<0;11;6m"),
        (Button::Back, b"\x1b[<128;10;6M", b"\x1b[<128;11;6m"),
    ];
    for (button, press, release) in reports {
        let (mut h, _rx) = side_by_side();
        wants_mouse(&mut h, P1);
        mouse(&mut h, MouseKind::Press(button), 50, 5);
        assert_eq!(h.typed(1), [press.to_vec()]);
        h.run(human(1), enter(P1)).unwrap();
        mouse(&mut h, MouseKind::Drag(button), 51, 5);
        assert_eq!(h.typed(1), nothing(), "no drag reaches a pane in copy mode");
        mouse(&mut h, MouseKind::Release(button), 51, 5);
        assert_eq!(h.typed(1), [release.to_vec()]);
    }
}

/// `send-keys -X name` on `pane`, with no clipboard.
fn act(pane: PaneId, name: &str) -> Command {
    Command::CopyModeAction {
        pane,
        action: CopyAction::from_name(name).unwrap(),
        count: 1,
        clipboard: None,
    }
}

/// What a program says to ask for button-event tracking in SGR form.
fn wants_mouse(h: &mut Harness, pane: PaneId) {
    h.state.pane_output(pane, b"\x1b[?1002h\x1b[?1006h");
}

/// Presses at `from`, drags through each of `to` and releases at the last
/// cell reached, all on client 1.
fn drag(h: &mut Harness, from: (u16, u16), to: &[(u16, u16)]) {
    mouse(h, PRESS, from.0, from.1);
    let mut end = from;
    for &(col, row) in to {
        mouse(h, DRAG, col, row);
        end = (col, row);
    }
    mouse(h, RELEASE, end.0, end.1);
}

/// The text of the newest automatic buffer.
fn newest(h: &Harness) -> Option<String> {
    h.state.buffers.newest_automatic().map(|b| b.text.clone())
}

/// How many paste buffers there are.
fn buffers(h: &Harness) -> usize {
    h.state.buffers.iter().count()
}

/// Whether pane `n` is in copy mode.
fn copying(h: &Harness, n: u32) -> bool {
    h.pane(n).copy.is_some()
}

/// Selects with a drag from column 0 to column 4 of `%0`'s first row,
/// which shows `hello world`, under `config`, and gives what it copied.
fn dragged_to_column_4(config: &str) -> Option<String> {
    let (mut h, _rx) = side_by_side();
    h.state.apply_config(config_from(config));
    h.state.pane_output(P0, b"hello world");
    drag(&mut h, (0, 0), &[(2, 0), (4, 0)]);
    newest(&h)
}

/// Drags on to column 5 of `%0`'s first row, which shows `hello world`,
/// releases there, and checks that the release copied `hello` and left
/// copy mode.
fn release_at_column_5_copies_hello(h: &mut Harness) {
    mouse(h, DRAG, 5, 0);
    mouse(h, RELEASE, 5, 0);
    assert_eq!(newest(h).as_deref(), Some("hello"));
    assert!(!copying(h, 0));
}

#[test]
fn a_drag_enters_copy_mode_and_the_release_copies_and_leaves_it() {
    let (mut h, mut rx) = side_by_side();
    h.state.pane_output(P0, b"hello world");
    drain(&mut rx);
    mouse(&mut h, PRESS, 0, 0);
    mouse(&mut h, DRAG, 3, 0);
    assert!(copying(&h, 0));
    assert_eq!(buffers(&h), 0);
    release_at_column_5_copies_hello(&mut h);
    let clipboard = ServerMessage::SetClipboard {
        text: "hello".into(),
    };
    assert!(drain(&mut rx).contains(&clipboard));
}

#[test]
fn under_vi_keys_the_cell_under_the_pointer_is_selected() {
    let vi = dragged_to_column_4("[options]\nmouse = true\nmode-keys = \"vi\"\n");
    assert_eq!(vi.as_deref(), Some("hello"));
    let emacs = dragged_to_column_4("[options]\nmouse = true\nmode-keys = \"emacs\"\n");
    assert_eq!(emacs.as_deref(), Some("hell"));
}

#[test]
fn a_click_without_a_drag_selects_nothing() {
    let (mut h, _rx) = side_by_side();
    h.state.pane_output(P0, b"hello world");
    drag(&mut h, (3, 0), &[]);
    assert!(!copying(&h, 0));
    assert_eq!(buffers(&h), 0);
}

#[test]
fn a_drag_past_the_pane_is_clamped_to_it() {
    let (mut h, _rx) = side_by_side();
    h.state.pane_output(P0, b"hello world\r\nsecond line");
    drag(&mut h, (0, 1), &[(60, 1)]);
    assert_eq!(newest(&h).as_deref(), Some("second line"));
    assert_eq!(h.focus_of(0).0, P0);
    assert!(!copying(&h, 1));
}

#[test]
fn a_drag_over_a_program_that_asked_reaches_it_and_selects_nothing() {
    let (mut h, _rx) = side_by_side();
    wants_mouse(&mut h, P1);
    drag(&mut h, (50, 5), &[(52, 5)]);
    assert_eq!(h.typed(1).len(), 3, "the press, the drag and the release");
    assert!(!copying(&h, 1));
    assert_eq!(buffers(&h), 0);
}

#[test]
fn in_copy_mode_a_drag_selects_even_when_the_program_asked() {
    let (mut h, _rx) = side_by_side();
    h.state.pane_output(P1, b"abcdef");
    wants_mouse(&mut h, P1);
    h.run(human(1), enter(P1)).unwrap();
    drag(&mut h, (41, 0), &[(44, 0)]);
    assert_eq!(newest(&h).as_deref(), Some("abc"));
    assert_eq!(h.typed(1), nothing());
}

#[test]
fn a_plain_click_in_copy_mode_leaves_it_and_its_selection_as_they_were() {
    let (mut h, _rx) = side_by_side();
    h.state.pane_output(P0, b"hello world");
    h.run(human(1), enter(P0)).unwrap();
    h.run(human(1), act(P0, "begin-selection")).unwrap();
    h.run(human(1), act(P0, "next-word")).unwrap();
    let state = |h: &Harness| {
        let copy = h.pane(0).copy.as_ref().unwrap();
        (copy.selection(), copy.cursor())
    };
    let before = state(&h);
    assert!(before.0.is_some());
    mouse(&mut h, PRESS, 8, 0);
    mouse(&mut h, RELEASE, 8, 0);
    assert!(copying(&h, 0));
    assert_eq!(state(&h), before);
    assert_eq!(buffers(&h), 0);
}

#[test]
fn a_panned_client_selects_the_cells_under_its_pointer() {
    let (mut h, _outboxes) = panned();
    h.state.pane_output(P1, b"abcdefgh");
    let client = ClientId(2);
    h.state.mouse(client, at(PRESS, 1, 0));
    h.state.mouse(client, at(DRAG, 4, 0));
    h.state.mouse(client, at(RELEASE, 4, 0));
    assert_eq!(newest(&h).as_deref(), Some("abc"), "columns 41 to 43");
}

/// `%0` showing `hello world` beside `%1`, the left button pressed on its
/// first cell, after `%0` entered copy mode if `in_copy_mode`. The
/// receiver is client 1's outbox.
fn pressed_on_hello(in_copy_mode: bool) -> (Harness, OutboxReceiver) {
    let (mut h, rx) = side_by_side();
    h.state.pane_output(P0, b"hello world");
    if in_copy_mode {
        h.run(human(1), enter(P0)).unwrap();
    }
    mouse(&mut h, PRESS, 0, 0);
    (h, rx)
}

/// [`pressed_on_hello`] outside copy mode, then dragged to select `hel`.
fn selecting_hello() -> (Harness, OutboxReceiver) {
    let (mut h, rx) = pressed_on_hello(false);
    mouse(&mut h, DRAG, 3, 0);
    (h, rx)
}

/// Drags on and releases on client 1, and asserts no buffer was made.
fn assert_the_rest_copies_nothing(h: &mut Harness) {
    mouse(h, DRAG, 5, 0);
    mouse(h, RELEASE, 5, 0);
    assert_eq!(buffers(h), 0);
}

#[test]
fn a_selection_ends_when_copy_mode_ends_before_the_release() {
    let (mut h, _rx) = pressed_on_hello(true);
    mouse(&mut h, DRAG, 2, 0);
    h.run(human(1), act(P0, "cancel")).unwrap();
    mouse(&mut h, DRAG, 4, 0);
    mouse(&mut h, RELEASE, 4, 0);
    assert!(!copying(&h, 0));
    assert_eq!(buffers(&h), 0);
    assert_eq!(h.typed(0), nothing());
}

#[test]
fn a_first_drag_after_copy_mode_ended_starts_the_selection_again() {
    let (mut h, _rx) = pressed_on_hello(true);
    h.run(human(1), act(P0, "cancel")).unwrap();
    mouse(&mut h, DRAG, 3, 0);
    let copy = h.pane(0).copy.as_ref();
    assert!(copy.is_some_and(|c| c.selection().is_some()));
}

#[test]
fn wide_characters_select_whole() {
    let (mut h, _rx) = side_by_side();
    h.state.pane_output(P0, "a中b".as_bytes());
    drag(&mut h, (2, 0), &[(4, 0)]);
    assert_eq!(newest(&h).as_deref(), Some("中b"));
}

#[test]
fn a_drag_over_a_scrolled_pane_selects_what_it_shows() {
    let (mut h, _rx) = side_by_side();
    h.state.pane_output(P0, b"marker\r\n");
    h.print_lines(0, 60);
    let scroll = Command::ScrollPane {
        pane: P0,
        lines: 38,
    };
    h.run(human(1), scroll).unwrap();
    assert_eq!(h.pane(0).screen.scroll_position().0, 38);
    drag(&mut h, (0, 0), &[(6, 0)]);
    assert_eq!(newest(&h).as_deref(), Some("marker"));
}

#[test]
fn a_selection_whose_pane_is_hidden_ends_without_a_copy() {
    let (mut h, _rx) = selecting_hello();
    h.human_selects(1);
    let zoom = Command::ZoomPane {
        window: WindowId(0),
        pane: None,
    };
    h.run(human(1), zoom).unwrap();
    assert_the_rest_copies_nothing(&mut h);
}

#[test]
fn a_respawn_ends_a_selection_grab() {
    let (mut h, _rx) = pressed_on_hello(false);
    respawn_restarted(&mut h, P0);
    mouse(&mut h, DRAG, 3, 0);
    assert!(!copying(&h, 0));
}

#[test]
fn a_pane_closed_mid_selection_ends_it_without_panicking() {
    let (mut h, _rx) = selecting_hello();
    h.run(human(1), Command::KillPane { pane: P0 }).unwrap();
    assert_the_rest_copies_nothing(&mut h);
}

#[test]
fn a_too_large_mouse_copy_is_shown_and_stays_in_copy_mode() {
    let (mut h, _rx) = past_the_buffer_limit();
    mouse(&mut h, PRESS, 0, 0);
    mouse(&mut h, DRAG, 1, 0);
    h.run(human(1), act(P0, "history-top")).unwrap();
    mouse(&mut h, RELEASE, 1, 0);
    assert!(
        h.shown(1).is_some_and(|m| m.contains("too large")),
        "{:?}",
        h.shown(1)
    );
    assert!(copying(&h, 0));
    assert_eq!(buffers(&h), 0);
}

/// Presses and releases the left button at `col`, `row` on client 1.
fn click(h: &mut Harness, col: u16, row: u16) {
    mouse(h, PRESS, col, row);
    mouse(h, RELEASE, col, row);
}

/// Side-by-side panes, `%0` showing `hello world` above `second`.
fn two_lines() -> Harness {
    let (mut h, _rx) = side_by_side();
    h.state.pane_output(P0, b"hello world\r\nsecond");
    h
}

/// [`two_lines`] after a double click on `world`, whose copy waits.
fn double_clicked_on_world() -> Harness {
    let mut h = two_lines();
    click(&mut h, 7, 0);
    click(&mut h, 7, 0);
    h
}

/// Moves the clock on `ms` milliseconds and acts on the mouse's timers.
fn later(h: &mut Harness, ms: u64) {
    h.clock.advance(Duration::from_millis(ms));
    h.state.mouse_due();
}

/// Triple-clicks `%0`'s row `row` and lets the copy's time come.
fn triple_click(h: &mut Harness, row: u16) {
    for _ in 0..3 {
        click(h, 7, row);
    }
    later(h, 300);
}

#[test]
fn a_double_click_selects_a_word_and_copies_it_300_ms_later() {
    let mut h = double_clicked_on_world();
    assert!(copying(&h, 0));
    assert_eq!(buffers(&h), 0);
    assert!(h.state.next_deadline().is_some());
    later(&mut h, 299);
    assert_eq!(buffers(&h), 0);
    later(&mut h, 1);
    assert_eq!(newest(&h).as_deref(), Some("world"));
    assert!(!copying(&h, 0));
    assert_eq!(h.state.next_deadline(), None);
}

#[test]
fn a_triple_click_copies_the_line_once() {
    let mut h = two_lines();
    triple_click(&mut h, 0);
    assert_eq!(buffers(&h), 1);
    assert_eq!(newest(&h).as_deref(), Some("hello world"));
}

#[test]
fn pasting_a_triple_clicked_line_types_no_enter() {
    let mut h = two_lines();
    triple_click(&mut h, 0);
    h.run(human(1), paste(0, None, false)).unwrap();
    assert_eq!(h.typed(0).concat(), b"hello world");
}

#[test]
fn a_triple_click_under_vi_keys_keeps_the_newline() {
    let mut h = two_lines();
    h.state
        .apply_config(config_from("[options]\nmouse = true\nmode-keys = \"vi\"\n"));
    triple_click(&mut h, 0);
    assert_eq!(newest(&h).as_deref(), Some("hello world\n"));
}

#[test]
fn a_triple_click_on_a_blank_line_copies_nothing_and_leaves_copy_mode() {
    let mut h = two_lines();
    triple_click(&mut h, 5);
    assert_eq!(buffers(&h), 0);
    assert!(!copying(&h, 0));
}

#[test]
fn clicks_more_than_300_ms_apart_are_single() {
    let mut h = two_lines();
    click(&mut h, 7, 0);
    h.clock.advance(Duration::from_millis(301));
    click(&mut h, 7, 0);
    assert!(!copying(&h, 0));
}

#[test]
fn clicks_in_two_panes_are_single() {
    let mut h = two_lines();
    click(&mut h, 7, 0);
    click(&mut h, 45, 0);
    assert!(!copying(&h, 0));
    assert!(!copying(&h, 1));
}

#[test]
fn a_fourth_click_makes_the_waiting_copy_first() {
    let mut h = two_lines();
    for _ in 0..4 {
        click(&mut h, 7, 0);
    }
    assert_eq!(newest(&h).as_deref(), Some("hello world"));
    assert!(!copying(&h, 0));
    assert_eq!(h.state.next_deadline(), None);
}

#[test]
fn a_double_click_whose_copy_mode_ended_copies_nothing() {
    let mut h = double_clicked_on_world();
    h.run(human(1), act(P0, "cancel")).unwrap();
    later(&mut h, 300);
    assert_eq!(buffers(&h), 0);
    assert_eq!(h.shown(1), None);
}

#[test]
fn a_double_click_over_a_program_that_asked_reaches_it() {
    let mut h = two_lines();
    wants_mouse(&mut h, P1);
    click(&mut h, 50, 5);
    click(&mut h, 50, 5);
    assert_eq!(h.typed(1).len(), 4);
    assert!(!copying(&h, 1));
}

#[test]
fn a_reload_that_turns_the_mouse_off_drops_a_waiting_copy() {
    let mut h = double_clicked_on_world();
    h.state
        .apply_config(config_from("[options]\nmouse = false\n"));
    later(&mut h, 300);
    assert_eq!(buffers(&h), 0);
}

/// How many lines `%0`'s copy-mode view is back from the bottom.
fn offset(h: &Harness) -> usize {
    let pane = h.pane(0);
    pane.copy.as_ref().unwrap().position(pane.size.rows).0
}

/// Side-by-side panes, `%0` with 60 lines printed, most of them history.
fn with_history() -> Harness {
    let (mut h, _rx) = side_by_side();
    h.print_lines(0, 60);
    h
}

/// [`with_history`] with `%0` in copy mode after the copy-mode actions
/// `steps`.
fn copying_history_after(steps: &[&str]) -> Harness {
    let mut h = with_history();
    copy_after(&mut h, steps);
    h
}

/// Puts `%0` in copy mode and runs the copy-mode actions `steps`.
fn copy_after(h: &mut Harness, steps: &[&str]) {
    h.run(human(1), enter(P0)).unwrap();
    for step in steps {
        h.run(human(1), act(P0, step)).unwrap();
    }
}

/// Presses the left button on row 10 of `%0` and drags to its `row`.
fn drag_from_row_10_to(h: &mut Harness, row: u16) {
    mouse(h, PRESS, 0, 10);
    mouse(h, DRAG, 0, row);
}

#[test]
fn a_drag_on_the_top_row_scrolls_up_now_and_every_50_ms() {
    let mut h = with_history();
    drag_from_row_10_to(&mut h, 0);
    assert_eq!(offset(&h), 1);
    later(&mut h, 49);
    assert_eq!(offset(&h), 1);
    later(&mut h, 1);
    assert_eq!(offset(&h), 2);
    mouse(&mut h, DRAG, 3, 0);
    assert_eq!(offset(&h), 2, "a report on the same edge does not step");
    mouse(&mut h, DRAG, 0, 5);
    later(&mut h, 50);
    assert_eq!(offset(&h), 2);
    assert_eq!(h.state.next_deadline(), None);
}

#[test]
fn a_drag_below_the_pane_scrolls_down() {
    let mut h = copying_history_after(&["page-up", "page-up"]);
    let before = offset(&h);
    drag_from_row_10_to(&mut h, 40);
    assert_eq!(offset(&h), before - 1);
}

#[test]
fn the_edge_scroll_stops_when_nothing_moves() {
    let mut h = copying_history_after(&["history-top"]);
    let top = offset(&h);
    drag_from_row_10_to(&mut h, 0);
    assert_eq!(offset(&h), top);
    assert_eq!(h.state.next_deadline(), None);
}

#[test]
fn the_release_copies_what_the_edge_scroll_reached() {
    let mut h = with_history();
    drag_from_row_10_to(&mut h, 0);
    later(&mut h, 50);
    later(&mut h, 50);
    mouse(&mut h, RELEASE, 0, 0);
    let text = newest(&h).unwrap();
    assert_eq!(text.lines().count(), 13, "{text:?}");
}

#[test]
fn the_edge_scroll_keeps_the_pointer_column_past_a_blank_line() {
    let (mut h, _rx) = side_by_side();
    h.state
        .pane_output(P0, "abcdefghij\r\n\r\n".repeat(30).as_bytes());
    mouse(&mut h, PRESS, 5, 10);
    mouse(&mut h, DRAG, 5, 0);
    let mut cols = Vec::new();
    for _ in 0..4 {
        later(&mut h, 50);
        cols.push(h.pane(0).copy.as_ref().unwrap().cursor().col);
    }
    assert!(cols.contains(&0), "a blank line was crossed: {cols:?}");
    let back = cols.windows(2).any(|pair| pair == [0, 5]);
    assert!(back, "the column comes back after it: {cols:?}");
}

#[test]
fn next_deadline_waits_for_the_edge_step() {
    let mut h = with_history();
    let start = h.state.now();
    drag_from_row_10_to(&mut h, 0);
    assert_eq!(
        h.state.next_deadline(),
        Some(start + Duration::from_millis(50))
    );
}

/// `select-window -l` in session `a`, as client 1.
fn back_to_last_window(h: &mut Harness) {
    let back = Command::SelectWindow {
        session: SessionId(0),
        target: WindowTarget::Last,
    };
    h.run(human(1), back).unwrap();
}

/// Under `window-size = "largest"`, client 2 (80x10) viewing the 80x24
/// `%0` after `lines` lines of output, its frame taken. The receiver is
/// client 2's outbox.
fn panned_down(lines: usize) -> (Harness, OutboxReceiver) {
    let (mut h, [_one, mut two]) = viewed_by_largest([Size::new(80, 24), Size::new(80, 10)]);
    h.settle();
    h.print_lines(0, lines);
    h.state.render_dirty();
    drain(&mut two);
    (h, two)
}

/// [`panned_down`], then client 2's mouse presses on its row `from` and
/// drags to its row `to`. Returns client 2's outbox and `%0`'s copy-mode
/// cursor row in its view.
fn panned_drag(lines: usize, from: u16, to: u16) -> (Harness, OutboxReceiver, usize) {
    let (mut h, two) = panned_down(lines);
    h.state.mouse(ClientId(2), at(PRESS, 0, from));
    h.state.mouse(ClientId(2), at(DRAG, 0, to));
    let row = cursor_row(&h);
    (h, two, row)
}

#[test]
fn a_drag_on_the_first_row_a_panned_client_shows_scrolls_up() {
    let (h, _two, row) = panned_drag(30, 5, 0);
    assert_eq!(
        row, 13,
        "the client shows rows 14 to 23; the edge stepped up from 14"
    );
    assert!(h.state.next_deadline().is_some());
}

#[test]
fn a_drag_on_the_last_row_a_panned_client_shows_scrolls_down() {
    let (h, _two, row) = panned_drag(3, 2, 9);
    assert_eq!(
        row, 10,
        "the client shows rows 0 to 9; the edge stepped down from 9"
    );
    assert!(h.state.next_deadline().is_some());
}

#[test]
fn a_drag_below_a_pane_panned_out_of_sight_scrolls_down() {
    let (mut h, [_one, mut two]) = viewed_by_largest([Size::new(80, 24), Size::new(80, 10)]);
    h.split(0, Axis::TopBottom, false);
    h.settle();
    h.print_lines(0, 60);
    h.print_lines(1, 30);
    h.run(human(1), enter(P0)).unwrap();
    h.run(human(1), act(P0, "page-up")).unwrap();
    h.state.render_dirty();
    drain(&mut two);
    h.state.mouse(ClientId(2), at(PRESS, 0, 5));
    h.human_selects(1);
    h.state.render_dirty();
    drain(&mut two);
    let seen = seen_by_2(&h);
    assert_eq!(seen, 14..24, "%0 is rows 0 to 11: none of it is shown");
    let before = offset(&h);
    h.state.mouse(ClientId(2), at(DRAG, 0, 0));
    assert_eq!(offset(&h), before - 1, "window row 14 is below %0");
    later(&mut h, 50);
    assert_eq!(offset(&h), before - 2, "the timer keeps scrolling down");
}

/// Client 2 resized to `size` and shown the frame that follows.
fn client_2_resized(h: &mut Harness, two: &mut OutboxReceiver, size: Size) {
    h.resize(2, size).unwrap();
    h.state.render_dirty();
    drain(two);
}

/// The window rows client 2's terminal shows, as the frame it took last
/// lays out the window on show.
fn seen_by_2(h: &Harness) -> std::ops::Range<u16> {
    let window = h.state.focus(ClientId(2)).unwrap().window;
    match h.state.client_view(ClientId(2), window) {
        super::ClientView::Current(_, seen) => seen,
        stale @ super::ClientView::Stale(_) => panic!("{stale:?}"),
    }
}

/// `%0`'s copy-mode cursor row in its view.
fn cursor_row(h: &Harness) -> usize {
    let copy = h.pane(0).copy.as_ref().unwrap();
    copy.cursor().line - copy.top()
}

#[test]
fn a_view_grown_past_the_pointer_stops_the_edge_scroll_and_keeps_the_selection() {
    let (mut h, mut two, row) = panned_drag(3, 2, 9);
    assert_eq!(row, 10);
    client_2_resized(&mut h, &mut two, Size::new(80, 24));
    let seen = seen_by_2(&h);
    assert_eq!(seen, 0..24, "the whole pane is shown: row 9 is inside it");
    later(&mut h, 50);
    assert_eq!(cursor_row(&h), 10, "the pointer is at no edge");
    assert_eq!(h.state.mouse_deadline(), None);
    h.state.mouse(ClientId(2), at(RELEASE, 0, 9));
    let text = newest(&h).unwrap();
    assert_eq!(text.split('\n').count(), 9, "rows 2 to 10: {text:?}");
}

#[test]
fn a_view_that_changes_with_the_pointer_still_on_its_edge_keeps_scrolling() {
    let (mut h, mut two, row) = panned_drag(30, 5, 0);
    assert_eq!(row, 13);
    client_2_resized(&mut h, &mut two, Size::new(80, 12));
    let seen = seen_by_2(&h);
    assert_eq!(
        seen,
        0..12,
        "the pointer, on the client's row 0, is on row 0"
    );
    let before = cursor_row(&h);
    later(&mut h, 50);
    assert_eq!(cursor_row(&h), before - 1, "the edge stepped up");
    assert!(h.state.mouse_deadline().is_some());
}

mod adjust;
mod buttons;
mod edge_row;
mod endings;
mod other_window;
mod rectangle;
