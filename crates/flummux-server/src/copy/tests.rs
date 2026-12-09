use flummux_config::ModeKeys;
use flummux_protocol::{Size, TermModes};

use super::{CopyMode, Ctx, Motion, Pos};
use crate::render::Look;
use crate::screen::frozen_lines;

/// The separators `word-separators` has by default.
pub(super) const SEPARATORS: &str = "!\"#$%&'()*+,-./:;<=>?@[\\]^`{|}~";

/// Copy mode on a `cols` x `rows` pane keeping `history` lines, fed
/// `output`, entered at the bottom.
pub(super) fn copy_of(cols: u16, rows: u16, history: usize, output: &[u8]) -> CopyMode {
    CopyMode::new(
        frozen_lines(Size { cols, rows }, history, output),
        0,
        rows,
        false,
    )
}

/// What a step needs on a pane of `rows` rows under `keys`.
pub(super) fn ctx(rows: u16, keys: ModeKeys) -> Ctx<'static> {
    Ctx {
        rows,
        keys,
        separators: SEPARATORS,
    }
}

/// The lines `0` to `n - 1`, one per row.
pub(super) fn numbered(n: usize) -> Vec<u8> {
    (0..n)
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join("\r\n")
        .into_bytes()
}

const MOTIONS: [Motion; 24] = [
    Motion::CursorLeft,
    Motion::CursorRight,
    Motion::CursorUp,
    Motion::CursorDown,
    Motion::StartOfLine,
    Motion::EndOfLine,
    Motion::BackToIndentation,
    Motion::NextWord,
    Motion::NextWordEnd,
    Motion::PreviousWord,
    Motion::NextSpace,
    Motion::NextSpaceEnd,
    Motion::PreviousSpace,
    Motion::TopLine,
    Motion::MiddleLine,
    Motion::BottomLine,
    Motion::ScrollUp,
    Motion::ScrollDown,
    Motion::PageUp,
    Motion::PageDown,
    Motion::HalfpageUp,
    Motion::HalfpageDown,
    Motion::HistoryTop,
    Motion::HistoryBottom,
];

/// The text of row `row` of a snapshot, trailing spaces trimmed.
fn row_text(snapshot: &crate::screen::Snapshot, row: u16) -> String {
    let cols = usize::from(snapshot.size.cols);
    let start = usize::from(row) * cols;
    let text: String = snapshot.cells[start..start + cols]
        .iter()
        .map(|c| c.ch)
        .collect();
    text.trim_end().to_owned()
}

#[test]
fn starts_at_the_pane_cursor_at_the_bottom() {
    let c = copy_of(10, 3, 100, b"a\r\nb\r\nc\r\nd\r\nhello");
    assert_eq!(c.cursor(), Pos { line: 4, col: 5 });
    assert_eq!(c.position(3), (0, 2));
}

#[test]
fn starting_scrolled_keeps_the_offset_and_puts_the_cursor_on_the_last_row() {
    let c = CopyMode::new(
        frozen_lines(Size { cols: 10, rows: 3 }, 100, b"a\r\nb\r\nc\r\nd\r\ne"),
        2,
        3,
        false,
    );
    assert_eq!(c.position(3), (2, 2));
    assert_eq!(c.cursor(), Pos { line: 2, col: 0 });
}

#[test]
fn end_of_line_differs_between_vi_and_emacs_and_crosses_wrapped_rows() {
    for (keys, col) in [(ModeKeys::Vi, 1), (ModeKeys::Emacs, 2)] {
        let mut c = copy_of(10, 3, 0, b"aaaaaaaaaabbbbbbbbbbcc");
        c.motion(Motion::HistoryTop, &ctx(3, keys));
        c.motion(Motion::EndOfLine, &ctx(3, keys));
        assert_eq!(c.cursor(), Pos { line: 2, col }, "{keys:?}");
        c.motion(Motion::StartOfLine, &ctx(3, keys));
        assert_eq!(c.cursor(), Pos { line: 0, col: 0 });
    }
}

#[test]
fn back_to_indentation_finds_the_first_text_of_the_logical_line() {
    let mut c = copy_of(4, 3, 0, b"     ab");
    let e = ctx(3, ModeKeys::Emacs);
    c.motion(Motion::BackToIndentation, &e);
    assert_eq!(c.cursor(), Pos { line: 1, col: 1 });
}

#[test]
fn left_and_right_cross_row_ends_and_stop_at_the_copy_ends() {
    let mut c = copy_of(10, 3, 0, b"ab\r\ncd");
    let vi = ctx(3, ModeKeys::Vi);
    c.motion(Motion::HistoryTop, &vi);
    c.motion(Motion::CursorLeft, &vi);
    assert_eq!(c.cursor(), Pos { line: 0, col: 0 });
    c.motion(Motion::CursorRight, &vi);
    c.motion(Motion::CursorRight, &vi);
    assert_eq!(c.cursor(), Pos { line: 1, col: 0 });
    c.motion(Motion::CursorLeft, &vi);
    assert_eq!(c.cursor(), Pos { line: 0, col: 1 });
    c.motion(Motion::HistoryBottom, &vi);
    c.motion(Motion::CursorRight, &vi);
    assert_eq!(c.cursor(), Pos { line: 2, col: 0 });
}

#[test]
fn vertical_moves_keep_and_clamp_the_column() {
    let mut c = copy_of(10, 3, 0, b"abcdef\r\nab\r\nabcdef");
    let vi = ctx(3, ModeKeys::Vi);
    c.move_to(Pos { line: 0, col: 4 }, &vi);
    assert_eq!(c.cursor(), Pos { line: 0, col: 4 });
    c.motion(Motion::CursorDown, &vi);
    assert_eq!(c.cursor(), Pos { line: 1, col: 1 });
    c.motion(Motion::CursorDown, &vi);
    assert_eq!(c.cursor(), Pos { line: 2, col: 1 });
    c.motion(Motion::CursorUp, &vi);
    c.motion(Motion::CursorUp, &vi);
    c.motion(Motion::CursorUp, &vi);
    assert_eq!(c.cursor(), Pos { line: 0, col: 1 });
}

#[test]
fn pages_halfpages_and_scrolls_keep_the_cursors_view_row() {
    let mut c = copy_of(10, 10, 100, &numbered(50));
    let e = ctx(10, ModeKeys::Emacs);
    c.motion(Motion::ScrollUp, &e);
    assert_eq!(c.position(10).0, 1);
    c.motion(Motion::PageUp, &e);
    assert_eq!(c.position(10).0, 9);
    c.motion(Motion::HalfpageDown, &e);
    assert_eq!(c.position(10).0, 4);
    assert_eq!(c.cursor().line - c.top(), 9);
    c.motion(Motion::TopLine, &e);
    assert_eq!(c.cursor().line, c.top());
    c.motion(Motion::MiddleLine, &e);
    assert_eq!(c.cursor().line - c.top(), 4);
    c.motion(Motion::BottomLine, &e);
    assert_eq!(c.cursor().line - c.top(), 9);
    c.motion(Motion::HistoryTop, &e);
    assert_eq!((c.top(), c.cursor()), (0, Pos { line: 0, col: 0 }));
    c.motion(Motion::PageUp, &e);
    assert_eq!(c.top(), 0);
    c.motion(Motion::HistoryBottom, &e);
    assert!(c.at_bottom(10));
    assert_eq!(c.cursor(), Pos { line: 49, col: 2 });
    c.motion(Motion::PageDown, &e);
    c.motion(Motion::ScrollDown, &e);
    assert_eq!(c.position(10), (0, 40));
}

#[test]
fn every_motion_on_a_blank_copy_stays_in_bounds() {
    for keys in [ModeKeys::Vi, ModeKeys::Emacs] {
        let mut c = copy_of(5, 2, 10, b"");
        for motion in MOTIONS {
            c.motion(motion, &ctx(2, keys));
            let at = c.cursor();
            assert!(at.line < 2 && at.col < 5, "{motion:?} {keys:?}: {at:?}");
            assert_eq!(c.position(2), (0, 0));
        }
    }
}

#[test]
fn cursor_never_rests_on_the_right_half_of_a_wide_character() {
    let mut c = copy_of(10, 3, 0, "a漢b".as_bytes());
    let e = ctx(3, ModeKeys::Emacs);
    c.motion(Motion::HistoryTop, &e);
    c.motion(Motion::CursorRight, &e);
    assert_eq!(c.cursor(), Pos { line: 0, col: 1 });
    c.motion(Motion::CursorRight, &e);
    assert_eq!(c.cursor(), Pos { line: 0, col: 3 });
    c.motion(Motion::CursorLeft, &e);
    assert_eq!(c.cursor(), Pos { line: 0, col: 1 });
    c.move_to(Pos { line: 0, col: 2 }, &e);
    assert_eq!(c.cursor(), Pos { line: 0, col: 1 });

    let mut c = copy_of(10, 3, 0, "漢\r\nabc".as_bytes());
    c.move_to(Pos { line: 1, col: 1 }, &e);
    c.motion(Motion::CursorUp, &e);
    assert_eq!(c.cursor(), Pos { line: 0, col: 0 });
}

#[test]
fn a_wide_character_ending_a_line_is_its_last_place_under_vi() {
    let mut c = copy_of(10, 3, 0, "ab漢".as_bytes());
    let vi = ctx(3, ModeKeys::Vi);
    c.motion(Motion::HistoryTop, &vi);
    c.motion(Motion::EndOfLine, &vi);
    assert_eq!(c.cursor(), Pos { line: 0, col: 2 });
    let e = ctx(3, ModeKeys::Emacs);
    c.motion(Motion::EndOfLine, &e);
    assert_eq!(c.cursor(), Pos { line: 0, col: 4 });
}

#[test]
fn fit_keeps_the_cursor_on_show_after_a_resize() {
    let mut c = copy_of(10, 10, 100, &numbered(50));
    assert_eq!(c.cursor().line, 49);
    c.fit(4);
    assert!((c.top()..c.top() + 4).contains(&c.cursor().line));
    c.motion(Motion::HistoryTop, &ctx(4, ModeKeys::Emacs));
    c.fit(20);
    assert_eq!(c.top(), 0);
}

#[test]
fn snapshot_draws_the_view_and_the_cursor() {
    let mut c = copy_of(10, 3, 0, b"abcdefgh\r\nxy");
    let snapshot = c.snapshot(
        Size::new(10, 3),
        TermModes::default(),
        &Look::default().mode,
        ModeKeys::Vi,
    );
    assert_eq!(row_text(&snapshot, 0), "abcdefgh");
    assert_eq!(row_text(&snapshot, 1), "xy");
    assert_eq!(snapshot.cells.len(), 30);
    assert_eq!(
        (
            snapshot.cursor.row,
            snapshot.cursor.col,
            snapshot.cursor.visible
        ),
        (1, 2, true)
    );

    c.move_to(Pos { line: 0, col: 7 }, &ctx(3, ModeKeys::Emacs));
    let narrow = c.snapshot(
        Size::new(5, 4),
        TermModes::default(),
        &Look::default().mode,
        ModeKeys::Vi,
    );
    assert_eq!(narrow.cells.len(), 20);
    assert_eq!(row_text(&narrow, 0), "abcde");
    assert_eq!(row_text(&narrow, 3), "");
    assert!(!narrow.cursor.visible);
}

#[test]
fn a_wide_character_cut_by_a_narrow_pane_is_not_drawn_half() {
    let c = copy_of(10, 2, 0, "abcd漢".as_bytes());
    let snapshot = c.snapshot(
        Size::new(5, 2),
        TermModes::default(),
        &Look::default().mode,
        ModeKeys::Vi,
    );
    assert_eq!(row_text(&snapshot, 0), "abcd");
    assert_eq!(snapshot.cells[4].width, flummux_protocol::CellWidth::Normal);
}
