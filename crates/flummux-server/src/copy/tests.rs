use flummux_config::ModeKeys;
use flummux_protocol::{Cell, Size, TermModes};

use super::action::{ALIASES, NAMES};
use super::{
    Acted, AfterCopy, CopyAction, CopyLimits, CopyMode, CopySource, Ctx, Motion, Pos, RectChange,
};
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

/// A copy of `output` on a pane `cols` wide and 3 rows high, with no
/// history kept, its cursor moved to the top under vi keys, and those keys.
pub(super) fn vi_at_top(cols: u16, output: &[u8]) -> (CopyMode, Ctx<'static>) {
    let mut c = copy_of(cols, 3, 0, output);
    let vi = ctx(3, ModeKeys::Vi);
    c.motion(Motion::HistoryTop, &vi);
    (c, vi)
}

/// A copy of `output` on a pane `cols` wide with a rectangle from `anchor`
/// to `cursor`, each a line and a column, made under `keys`.
pub(super) fn rect_of(
    cols: u16,
    output: &[u8],
    keys: ModeKeys,
    anchor: (usize, u16),
    cursor: (usize, u16),
) -> CopyMode {
    let mut c = copy_of(cols, 3, 0, output);
    let k = ctx(3, keys);
    let pos = |(line, col)| Pos { line, col };
    c.move_to(pos(anchor), &k);
    c.begin_selection();
    c.set_rect(true);
    c.move_to(pos(cursor), &k);
    c
}

/// The columns drawn in the look's `mode` style on each row of a pane of
/// `size` showing `c` under `keys`.
pub(super) fn painted(c: &CopyMode, size: Size, keys: ModeKeys) -> Vec<Vec<usize>> {
    let look = Look::default();
    let snapshot = c.snapshot(size, TermModes::default(), &look, keys);
    let columns = |row: &[Cell]| {
        (0..row.len())
            .filter(|&col| row[col].bg == look.mode.bg)
            .collect()
    };
    snapshot
        .cells
        .chunks(usize::from(size.cols))
        .map(columns)
        .collect()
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
    let (mut c, vi) = vi_at_top(10, b"ab\r\ncd");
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

/// A line that wraps, then four short ones: on a view 10 columns wide and 5
/// rows high, at the bottom, the top row is the wrapped line's second.
const WRAPPED_ABOVE: &[u8] = b"abcdefghijABCDEFGHIJ\r\nline 2\r\nline 3\r\nline 4\r\nline 5";

#[test]
fn top_middle_and_bottom_line_go_to_the_first_column() {
    for keys in [ModeKeys::Vi, ModeKeys::Emacs] {
        let k = ctx(5, keys);
        for (motion, line) in [
            (Motion::TopLine, 1),
            (Motion::MiddleLine, 3),
            (Motion::BottomLine, 5),
        ] {
            for from in [2, line] {
                let mut c = copy_of(10, 5, 100, WRAPPED_ABOVE);
                c.move_to(Pos { line: from, col: 4 }, &k);
                assert_eq!(c.cursor(), Pos { line: from, col: 4 });
                c.motion(motion, &k);
                let at = (c.top(), c.cursor());
                assert_eq!(at, (1, Pos { line, col: 0 }), "{motion:?} {keys:?}");
            }
        }
    }
}

#[test]
fn a_selection_made_with_top_line_holds_the_lines_beginning() {
    for (keys, extended) in [
        (ModeKeys::Vi, "ABCDEFGHIJ\nline 2\nline"),
        (ModeKeys::Emacs, "ABCDEFGHIJ\nline 2\nlin"),
    ] {
        let k = ctx(5, keys);
        let mut c = copy_of(10, 5, 100, WRAPPED_ABOVE);
        c.move_to(Pos { line: 3, col: 3 }, &k);
        c.motion(Motion::TopLine, &k);
        c.begin_selection();
        c.motion(Motion::EndOfLine, &k);
        assert_eq!(c.selection_text(keys, MAX), "ABCDEFGHIJ", "{keys:?}");

        c.move_to(Pos { line: 3, col: 3 }, &k);
        c.begin_selection();
        c.motion(Motion::TopLine, &k);
        assert_eq!(c.selection_text(keys, MAX), extended, "{keys:?}");
    }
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
    let (mut c, vi) = vi_at_top(10, "ab漢".as_bytes());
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
        &Look::default(),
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
        &Look::default(),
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
        &Look::default(),
        ModeKeys::Vi,
    );
    assert_eq!(row_text(&snapshot, 0), "abcd");
    assert_eq!(snapshot.cells[4].width, flummux_protocol::CellWidth::Normal);
}

const MAX: usize = crate::buffers::MAX_BUFFER_BYTES;

/// What bounds a person's copy.
pub(super) const PERSON: CopyLimits = CopyLimits {
    agent: None,
    bytes: MAX,
};

#[test]
fn every_name_round_trips_and_aliases_map_to_copies() {
    for &(name, action) in NAMES {
        assert_eq!(CopyAction::from_name(name), Some(action), "{name}");
        assert_eq!(action.name(), name);
    }
    assert_eq!(NAMES.len(), 42);
    assert_eq!(
        CopyAction::from_name("copy-pipe-and-cancel"),
        CopyAction::from_name("copy-selection-and-cancel")
    );
    assert_eq!(
        CopyAction::from_name("copy-pipe-line"),
        CopyAction::from_name("copy-line")
    );
    for &(alias, name) in ALIASES {
        assert!(CopyAction::from_name(name).is_some(), "{alias} -> {name}");
        assert_eq!(CopyAction::from_name(alias), CopyAction::from_name(name));
    }
    assert_eq!(CopyAction::from_name("search-forward"), None);
}

#[test]
fn copies_say_what_they_copy_and_what_follows() {
    let what = |name| CopyAction::from_name(name).and_then(CopyAction::copies);
    let parts = |name| what(name).map(|w| (w.source(), w.append(), w.then()));
    assert_eq!(
        parts("copy-selection-no-clear"),
        Some((CopySource::Selection, false, AfterCopy::Keep))
    );
    assert_eq!(
        parts("append-selection-and-cancel"),
        Some((CopySource::Selection, true, AfterCopy::Cancel))
    );
    assert_eq!(
        parts("copy-end-of-line"),
        Some((CopySource::EndOfLine, false, AfterCopy::Clear))
    );
    assert_eq!(
        parts("copy-line-and-cancel"),
        Some((CopySource::Line, false, AfterCopy::Cancel))
    );
    assert_eq!(what("cursor-up"), None);
}

#[test]
fn a_count_repeats_a_motion_and_stops_when_nothing_moves() {
    let mut c = copy_of(10, 5, 100, &numbered(20));
    let e = ctx(5, ModeKeys::Emacs);
    assert_eq!(
        c.act(CopyAction::Move(Motion::CursorUp), 3, &e, PERSON),
        Acted::Stayed
    );
    assert_eq!(c.cursor().line, 16);
    c.act(CopyAction::Move(Motion::CursorUp), 65_535, &e, PERSON);
    assert_eq!(c.cursor().line, 0);
}

#[test]
fn copy_and_cancel_returns_the_text_and_what_follows() {
    let mut c = copy_of(20, 3, 0, b"abcdef");
    let vi = ctx(3, ModeKeys::Vi);
    c.act(CopyAction::Move(Motion::HistoryTop), 1, &vi, PERSON);
    c.act(CopyAction::BeginSelection, 1, &vi, PERSON);
    c.act(CopyAction::Move(Motion::CursorRight), 2, &vi, PERSON);
    let copy = CopyAction::from_name("copy-selection-and-cancel").unwrap();
    assert_eq!(
        c.act(copy, 5, &vi, PERSON),
        Acted::Copied {
            text: "abc".to_owned(),
            append: false,
            then: AfterCopy::Cancel
        }
    );
    let line = CopyAction::from_name("copy-line").unwrap();
    assert_eq!(
        c.act(line, 1, &vi, PERSON),
        Acted::Copied {
            text: "abcdef".to_owned(),
            append: false,
            then: AfterCopy::Clear
        }
    );
}

#[test]
fn cancel_leaves_and_exit_at_bottom_leaves_on_reaching_it() {
    let e = ctx(3, ModeKeys::Emacs);
    for (exit_at_bottom, after) in [(true, Acted::Left), (false, Acted::Stayed)] {
        let lines = frozen_lines(Size { cols: 10, rows: 3 }, 100, &numbered(20));
        let mut c = CopyMode::new(lines, 0, 3, exit_at_bottom);
        c.act(CopyAction::Move(Motion::PageUp), 1, &e, PERSON);
        assert_eq!(
            c.act(CopyAction::Move(Motion::CursorUp), 1, &e, PERSON),
            Acted::Stayed
        );
        assert_eq!(
            c.act(CopyAction::Move(Motion::PageDown), 1, &e, PERSON),
            after
        );
    }
    let mut c = copy_of(10, 3, 0, b"x");
    assert_eq!(c.act(CopyAction::Cancel, 1, &e, PERSON), Acted::Left);
}

#[test]
fn rect_changes_toggle_on_and_off() {
    let mut c = copy_of(10, 3, 0, b"x");
    let e = ctx(3, ModeKeys::Emacs);
    let mut rect = |change| {
        c.act(CopyAction::Rect(change), 1, &e, PERSON);
        c.rect()
    };
    assert!(rect(RectChange::Toggle));
    assert!(!rect(RectChange::Toggle));
    assert!(rect(RectChange::On));
    assert!(rect(RectChange::On));
    assert!(!rect(RectChange::Off));
}

/// A line that fills a 20-column copy, and a line after it.
const FULL_LINE: &[u8] = b"abcdefghijklmnopqrst\r\nnext";

#[test]
fn emacs_selects_the_last_character_of_a_full_line() {
    let emacs = ctx(3, ModeKeys::Emacs);
    let moves: [fn(&mut CopyMode, &Ctx<'_>); 3] = [
        |c, k| c.motion(Motion::EndOfLine, k),
        |c, k| c.motion(Motion::NextWordEnd, k),
        |c, k| {
            for _ in 0..20 {
                c.motion(Motion::CursorRight, k);
            }
        },
    ];
    for (i, end) in moves.into_iter().enumerate() {
        let mut c = copy_of(20, 3, 0, FULL_LINE);
        c.motion(Motion::HistoryTop, &emacs);
        c.begin_selection();
        end(&mut c, &emacs);
        assert_eq!(c.cursor(), Pos { line: 0, col: 20 }, "move {i}");
        let text = c.selection_text(ModeKeys::Emacs, MAX);
        assert_eq!(text, "abcdefghijklmnopqrst", "move {i}");
    }
    let mut c = copy_of(20, 3, 0, FULL_LINE);
    c.motion(Motion::HistoryTop, &emacs);
    c.select_word(&emacs);
    assert_eq!(
        c.selection_text(ModeKeys::Emacs, MAX),
        "abcdefghijklmnopqrst"
    );
    c.motion(Motion::CursorRight, &emacs);
    assert_eq!(c.cursor(), Pos { line: 1, col: 0 });
}

#[test]
fn an_emacs_cursor_past_a_full_line_is_drawn_on_its_last_column() {
    let mut c = copy_of(20, 3, 0, FULL_LINE);
    let emacs = ctx(3, ModeKeys::Emacs);
    c.motion(Motion::HistoryTop, &emacs);
    c.motion(Motion::EndOfLine, &emacs);
    let snapshot = c.snapshot(
        Size::new(20, 3),
        TermModes::default(),
        &Look::default(),
        ModeKeys::Emacs,
    );
    let cursor = snapshot.cursor;
    assert_eq!((cursor.row, cursor.col, cursor.visible), (0, 19, true));
}

#[test]
fn an_emacs_cursor_stays_within_a_row_that_wraps() {
    let mut c = copy_of(10, 3, 0, b"aaaaaaaaaabb");
    let emacs = ctx(3, ModeKeys::Emacs);
    c.motion(Motion::HistoryTop, &emacs);
    c.move_to(Pos { line: 0, col: 10 }, &emacs);
    assert_eq!(c.cursor(), Pos { line: 0, col: 9 });
}

#[test]
fn right_crosses_a_wrap_after_a_wide_character_ending_the_row() {
    for keys in [ModeKeys::Vi, ModeKeys::Emacs] {
        let mut c = copy_of(4, 3, 0, "ab漢x".as_bytes());
        let k = ctx(3, keys);
        c.motion(Motion::HistoryTop, &k);
        c.move_to(Pos { line: 0, col: 2 }, &k);
        c.motion(Motion::CursorRight, &k);
        assert_eq!(c.cursor(), Pos { line: 1, col: 0 }, "{keys:?}");
    }
}

#[test]
fn an_emacs_word_selection_ending_a_wrapped_row_keeps_its_last_character() {
    let mut c = copy_of(4, 3, 0, b"abcd ef");
    let emacs = ctx(3, ModeKeys::Emacs);
    c.motion(Motion::HistoryTop, &emacs);
    c.select_word(&emacs);
    assert_eq!(c.cursor(), Pos { line: 1, col: 0 });
    assert_eq!(c.selection_text(ModeKeys::Emacs, MAX), "abcd");
}

/// X2: what copy mode shows, and what a copy gives.
#[test]
fn x2_one_column_shows_a_question_mark_and_copies_the_character() {
    let top_row = |c: &CopyMode, cols| {
        let look = Look::default();
        let size = Size::new(cols, 3);
        row_text(
            &c.snapshot(size, TermModes::default(), &look, ModeKeys::Vi),
            0,
        )
    };
    let (mut c, vi) = vi_at_top(1, "漢b".as_bytes());
    for cols in [1, 2, 10] {
        assert_eq!(top_row(&c, cols), "?", "shown at {cols} columns");
    }
    c.begin_selection();
    c.motion(Motion::CursorDown, &vi);
    assert_eq!(c.selection_text(ModeKeys::Vi, MAX), "漢b");
    let (squeezed_later, _) = vi_at_top(10, "漢b".as_bytes());
    assert_eq!(top_row(&squeezed_later, 1), "?");
}
