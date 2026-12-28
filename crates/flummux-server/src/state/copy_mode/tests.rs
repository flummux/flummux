//! Copy mode on a pane: entering it, running its commands, and what output,
//! resizes and closing do to it.

use std::fmt::Write as _;

use flummux_config::StatusPosition;
use flummux_protocol::{Color, CursorStyle, Size};

use super::super::harness::{
    Command, Harness, INPUT_BACKLOG, P0, P1, PaneId, human, past_the_buffer_limit,
};
use crate::buffers::{BufferError, MAX_BUFFER_BYTES};
use crate::command::{Axis, CommandError, Outcome};
use crate::copy::{AtCell, CopyAction};
use crate::model::{ClientId, SessionId};
use crate::outbox::OutboxReceiver;
use crate::render::PaneView;
use crate::testing::config_from;

/// `copy-mode` on `pane`.
pub(super) fn enter(pane: PaneId) -> Command {
    Command::EnterCopyMode {
        pane,
        page_up: false,
        exit_at_bottom: false,
    }
}

/// `send-keys -X name` on `pane`, with no clipboard.
pub(super) fn act(pane: PaneId, name: &str) -> Command {
    acting(pane, name, None)
}

/// `send-keys -X name` on `pane`, copying to `clipboard`'s clipboard.
pub(super) fn acting(pane: PaneId, name: &str, clipboard: Option<ClientId>) -> Command {
    Command::CopyModeAction {
        pane,
        action: CopyAction::from_name(name).unwrap(),
        count: 1,
        clipboard,
    }
}

/// Runs each named copy-mode command on `pane` as client 1, expecting
/// success.
pub(super) fn acts(h: &mut Harness, pane: PaneId, names: &[&str]) {
    for name in names {
        h.run(human(1), act(pane, name)).unwrap();
    }
}

/// The rows `%0` is drawn with.
fn shown(h: &Harness) -> Vec<String> {
    let snapshot = drawn(h).snapshot;
    let cols = usize::from(snapshot.size.cols);
    snapshot
        .cells
        .chunks(cols)
        .map(|row| {
            row.iter()
                .map(|c| c.ch)
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect()
}

/// Client 1 viewing `%0` after it printed `output`, in copy mode with a
/// selection begun at the top of history and then `moves` made.
fn selecting(output: &[u8], moves: &[&str]) -> (Harness, OutboxReceiver) {
    let (mut h, rx) = Harness::viewing(INPUT_BACKLOG);
    h.state.pane_output(P0, output);
    h.run(human(1), enter(P0)).unwrap();
    acts(&mut h, P0, &["history-top", "begin-selection"]);
    acts(&mut h, P0, moves);
    (h, rx)
}

/// Client 1 viewing `%0` after `lines` lines of output, in copy mode at the
/// bottom.
fn entered_after(lines: usize) -> (Harness, OutboxReceiver) {
    let (mut h, rx) = Harness::viewing(INPUT_BACKLOG);
    h.print_lines(0, lines);
    h.run(human(1), enter(P0)).unwrap();
    (h, rx)
}

/// Client 1 viewing `%0` after 100 lines, put in copy mode a page up with
/// `-e`.
fn entered_with_e() -> (Harness, OutboxReceiver) {
    let (mut h, rx) = Harness::viewing(INPUT_BACKLOG);
    h.print_lines(0, 100);
    let enter_e = Command::EnterCopyMode {
        pane: P0,
        page_up: true,
        exit_at_bottom: true,
    };
    h.run(human(1), enter_e).unwrap();
    (h, rx)
}

/// What a copy-mode command that copied nothing and ended copy mode gives.
fn left_without_a_copy() -> Outcome {
    Outcome::CopyModeActed {
        buffer: None,
        clipboard: false,
        left: true,
    }
}

/// `n` lines, each `text` and its number.
fn numbered(text: &str, n: usize) -> String {
    let mut lines = String::new();
    for i in 0..n {
        write!(lines, "{text}{i}\r\n").unwrap();
    }
    lines
}

/// The text of the newest automatic buffer.
pub(super) fn newest(h: &Harness) -> Option<String> {
    h.state
        .buffers
        .newest_automatic()
        .map(|buffer| buffer.text.clone())
}

#[test]
fn entering_freezes_the_pane_until_cancel() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    h.print_lines(0, 5);
    h.take_dirty(0);
    assert_eq!(
        h.run(human(1), enter(P0)).ok(),
        Some(Outcome::CopyModeEntered)
    );
    assert!(h.take_dirty(0));
    let frozen = shown(&h);
    h.state.pane_output(P0, b"new output\r\n");
    assert_eq!(shown(&h), frozen);
    h.run(human(1), act(P0, "cancel")).unwrap();
    assert!(h.pane(0).copy.is_none());
}

#[test]
fn copy_selection_and_cancel_makes_a_buffer_and_leaves() {
    let (mut h, _rx) = selecting(b"first line\r\nsecond", &["end-of-line"]);
    assert_eq!(
        h.run(human(1), act(P0, "copy-selection-and-cancel")).ok(),
        Some(Outcome::CopyModeActed {
            buffer: Some("buffer0".to_owned()),
            clipboard: false,
            left: true,
        })
    );
    assert_eq!(newest(&h).as_deref(), Some("first line"));
    assert!(h.pane(0).copy.is_none());
}

#[test]
fn copy_selection_clears_the_selection_and_no_clear_keeps_it() {
    let (mut h, _rx) = selecting(b"abc", &["cursor-right"]);
    acts(&mut h, P0, &["copy-selection-no-clear"]);
    assert!(h.pane(0).copy.as_ref().unwrap().selection().is_some());
    acts(&mut h, P0, &["copy-selection"]);
    let copy = h.pane(0).copy.as_ref().unwrap();
    assert!(copy.selection().is_none());
    assert_eq!(newest(&h).as_deref(), Some("a"));
    assert_eq!(h.state.buffers.iter().count(), 2);
}

#[test]
fn appended_line_selections_run_together_under_emacs_keys() {
    let (mut h, _rx) = selecting(b"one\r\ntwo", &[]);
    acts(&mut h, P0, &["select-line", "copy-selection"]);
    acts(
        &mut h,
        P0,
        &["cursor-down", "select-line", "append-selection"],
    );
    assert_eq!(newest(&h).as_deref(), Some("onetwo"));
}

#[test]
fn a_copy_with_no_selection_makes_no_buffer_and_still_cancels() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    h.run(human(1), enter(P0)).unwrap();
    assert_eq!(
        h.run(human(1), act(P0, "copy-selection-and-cancel")).ok(),
        Some(left_without_a_copy())
    );
    assert_eq!(h.state.buffers.iter().count(), 0);
}

#[test]
fn selection_survives_eviction_and_clear() {
    let config = config_from("[options]\nhistory-limit = 10\n");
    let (mut h, _rx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24));
    h.state.pane_output(P0, numbered("line", 5).as_bytes());
    h.run(human(1), enter(P0)).unwrap();
    acts(
        &mut h,
        P0,
        &[
            "history-top",
            "begin-selection",
            "cursor-down",
            "end-of-line",
        ],
    );
    h.state.pane_output(P0, numbered("", 200).as_bytes());
    h.state.pane_output(P0, b"\x1b[2J\x1b[3J");
    acts(&mut h, P0, &["copy-selection"]);
    assert_eq!(newest(&h).as_deref(), Some("line0\nline1"));
}

#[test]
fn a_command_on_a_pane_not_in_copy_mode_fails() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    assert!(matches!(
        h.run(human(1), act(P0, "cursor-up")),
        Err(CommandError::NotInCopyMode(P0))
    ));
    assert_eq!(
        CommandError::NotInCopyMode(P0).to_string(),
        "pane %0 is not in copy mode"
    );
}

#[test]
fn entering_again_keeps_the_selection_and_u_pages_up() {
    let (mut h, _rx) = entered_after(100);
    acts(&mut h, P0, &["begin-selection"]);
    let page_up = Command::EnterCopyMode {
        pane: P0,
        page_up: true,
        exit_at_bottom: false,
    };
    h.run(human(1), page_up).unwrap();
    let copy = h.pane(0).copy.as_ref().unwrap();
    assert!(copy.selection().is_some());
    assert_eq!(copy.position(24).0, 22);
}

#[test]
fn entering_a_scrolled_pane_starts_at_its_offset_and_resets_it() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    h.print_lines(0, 40);
    h.run(human(1), Command::ScrollPane { pane: P0, lines: 5 })
        .unwrap();
    h.run(human(1), enter(P0)).unwrap();
    let pane = h.pane(0);
    assert_eq!(pane.copy.as_ref().unwrap().position(pane.size.rows).0, 5);
    assert_eq!(pane.screen.scroll_position().0, 0);
}

#[test]
fn exit_at_bottom_leaves_when_scrolling_reaches_the_bottom() {
    let (mut h, _rx) = entered_with_e();
    assert_eq!(
        h.run(human(1), act(P0, "page-down")).ok(),
        Some(left_without_a_copy())
    );
    assert!(h.pane(0).copy.is_none());
}

#[test]
fn resizing_keeps_cursor_selection_and_text() {
    let lines = numbered("a long line number ", 30);
    let (mut h, _rx) = selecting(lines.as_bytes(), &["cursor-down", "end-of-line"]);
    let before = h.pane(0).copy.as_ref().unwrap().cursor();
    h.resize(1, Size::new(10, 4)).unwrap();
    assert_eq!(h.pane(0).copy.as_ref().unwrap().cursor(), before);
    shown(&h);
    acts(&mut h, P0, &["copy-selection"]);
    assert_eq!(
        newest(&h).as_deref(),
        Some("a long line number 0\na long line number 1")
    );
}

#[test]
fn alternate_screen_copies_the_screen_alone() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    h.print_lines(0, 100);
    h.state.pane_output(P0, b"\x1b[?1049hx");
    h.run(human(1), enter(P0)).unwrap();
    let pane = h.pane(0);
    assert_eq!(pane.copy.as_ref().unwrap().position(pane.size.rows), (0, 0));
}

#[test]
fn a_too_large_copy_fails_and_stays_in_copy_mode() {
    let (mut h, _rx) = past_the_buffer_limit();
    h.run(human(1), enter(P0)).unwrap();
    acts(
        &mut h,
        P0,
        &["history-top", "begin-selection", "history-bottom"],
    );
    let result = h.run(human(1), act(P0, "copy-selection-and-cancel"));
    assert!(
        matches!(result, Err(CommandError::Buffer(BufferError::TooLarge(n))) if n > MAX_BUFFER_BYTES),
        "{result:?}"
    );
    assert!(h.pane(0).copy.is_some());
    assert_eq!(h.state.buffers.iter().count(), 0);
}

#[test]
fn killing_a_pane_in_copy_mode_is_clean() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    h.split(0, Axis::LeftRight, false);
    h.run(human(1), enter(P1)).unwrap();
    assert_eq!(
        h.run(human(1), Command::KillPane { pane: P1 }).ok(),
        Some(Outcome::PaneKilled)
    );
    assert!(matches!(
        h.run(human(1), act(P1, "cancel")),
        Err(CommandError::PaneNotFound(P1))
    ));
}

/// How `%0` is drawn in session `$0`'s view.
pub(super) fn drawn(h: &Harness) -> PaneView {
    let view = h.state.view(SessionId(0)).unwrap();
    view.panes.into_iter().next().unwrap()
}

#[test]
fn view_of_a_pane_in_copy_mode_shows_the_copy_marker_and_cursor() {
    let (mut h, _rx) = entered_after(30);
    let history = h.pane(0).copy.as_ref().unwrap().position(24).1;
    assert!(history > 0);
    let pane = drawn(&h);
    assert_eq!(pane.scroll, Some((0, history)));
    assert!(pane.snapshot.cursor.visible);
    h.state.pane_output(P0, b"\x1b[2Jnew");
    assert_eq!(drawn(&h).snapshot.cells, pane.snapshot.cells);
    assert_eq!(shown(&h)[0], "line");
}

#[test]
fn copy_mode_shows_the_terminals_own_cursor() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    h.state.pane_output(P0, b"\x1b[6 q");
    h.run(human(1), enter(P0)).unwrap();
    assert_eq!(drawn(&h).snapshot.cursor.style, CursorStyle::default());
    acts(&mut h, P0, &["cancel"]);
    assert_eq!(drawn(&h).snapshot.cursor.style.decscusr(), 6);
}

#[test]
fn a_pane_in_copy_mode_is_drawn_under_a_top_bar_and_pages_by_its_own_rows() {
    let (mut h, _rx) = Harness::viewing_options(|o| o.status_position = StatusPosition::Top);
    assert_eq!(h.pane(0).size.rows, 23);
    h.print_lines(0, 100);
    h.run(human(1), enter(P0)).unwrap();
    h.run(human(1), act(P0, "page-up")).unwrap();
    let history = h.pane(0).copy.as_ref().unwrap().position(23).1;
    assert!(h.frame_row(1, 0).starts_with("[a] 0:"));
    let top = h.frame_row(1, 1);
    assert!(
        top.trim_end().ends_with(&format!("[21/{history}]")),
        "{top:?}"
    );
}

#[test]
fn the_selection_is_drawn_in_mode_style() {
    let config = config_from("[options]\nmode-style = \"bg=red\"\n");
    let (mut h, _rx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24));
    h.print_lines(0, 30);
    h.run(human(1), enter(P0)).unwrap();
    acts(
        &mut h,
        P0,
        &["history-top", "begin-selection", "cursor-right"],
    );
    let red = Color::Indexed(1);
    let cells = drawn(&h).snapshot.cells;
    assert_eq!(cells[0].bg, red);
    assert_ne!(cells[1].bg, red);
}

#[test]
fn a_cursor_past_a_narrowed_pane_is_not_drawn() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    h.state.pane_output(P0, "x".repeat(70).as_bytes());
    h.run(human(1), enter(P0)).unwrap();
    assert!(drawn(&h).snapshot.cursor.visible);
    h.resize(1, Size::new(40, 24)).unwrap();
    h.state.render_dirty();
    let pane = drawn(&h);
    assert_eq!(pane.snapshot.size.cols, 40);
    assert!(!pane.snapshot.cursor.visible);
}

#[test]
fn scroll_pane_moves_the_copy_view_not_the_live_one() {
    let (mut h, _rx) = entered_after(40);
    assert_eq!(
        h.run(human(1), Command::ScrollPane { pane: P0, lines: 3 })
            .ok(),
        Some(Outcome::PaneScrolled)
    );
    let pane = h.pane(0);
    assert_eq!(pane.copy.as_ref().unwrap().position(pane.size.rows).0, 3);
    assert_eq!(pane.screen.scroll_position().0, 0);
}

#[test]
fn scrolling_down_to_the_bottom_leaves_copy_mode_with_e() {
    let (mut h, _rx) = entered_with_e();
    let down = Command::ScrollPane {
        pane: P0,
        lines: -1000,
    };
    h.run(human(1), down).unwrap();
    assert!(h.pane(0).copy.is_none());
}

#[test]
fn a_resize_keeps_the_view_at_the_bottom_and_the_cursor_on_show() {
    let (mut h, _rx) = entered_after(100);
    for rows in [10, 40] {
        h.resize(1, Size::new(80, rows)).unwrap();
        h.state.render_dirty();
        let pane = drawn(&h);
        let (back, most) = pane.scroll.unwrap();
        assert_eq!(back, 0, "{rows} rows: still at the bottom");
        let copy = h.pane(0).copy.as_ref().unwrap();
        assert_eq!(most, copy.position(h.pane(0).size.rows).1, "{rows} rows");
        assert!(pane.snapshot.cursor.visible, "{rows} rows");
    }
}

#[test]
fn copy_mode_at_selects_a_word_at_a_cell_and_needs_copy_mode() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    h.state.pane_output(P0, b"hello world");
    let at = |then| Command::CopyModeAt {
        pane: P0,
        col: 7,
        row: 0,
        then,
    };
    assert!(matches!(
        h.run(human(1), at(AtCell::SelectWord)),
        Err(CommandError::NotInCopyMode(P0))
    ));
    h.run(human(1), enter(P0)).unwrap();
    h.run(human(1), at(AtCell::SelectWord)).unwrap();
    h.run(human(1), act(P0, "copy-selection")).unwrap();
    assert_eq!(
        h.state.buffers.newest_automatic().map(|b| b.text.as_str()),
        Some("world")
    );
}

#[test]
fn a_copy_that_ends_a_rectangle_brings_the_cursor_back() {
    let moves = ["rectangle-on", "end-of-line", "cursor-down"];
    for (copy, col) in [("copy-selection-no-clear", 80), ("copy-selection", 2)] {
        let (mut h, _rx) = selecting(b"abcdefgh\r\nab\r\n", &moves);
        acts(&mut h, P0, &[copy]);
        assert_eq!(newest(&h).as_deref(), Some("abcdefgh\nab"), "{copy}");
        let cursor = h.pane(0).copy.as_ref().unwrap().cursor();
        assert_eq!((cursor.line, cursor.col), (1, col), "{copy}");
    }
}
