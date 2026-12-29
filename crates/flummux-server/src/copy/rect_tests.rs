//! How far the cursor goes while a rectangle is selected.

use flummux_config::ModeKeys;
use flummux_protocol::{CellWidth, Size, TermModes};

use super::tests::{PERSON, copy_of, ctx, rect_of};
use super::{AtCell, CopyAction, CopyMode, Motion, Pos, RectChange};
use crate::render::Look;

const KEYS: [ModeKeys; 2] = [ModeKeys::Vi, ModeKeys::Emacs];
/// A table whose middle row is short.
const TABLE: &[u8] = b"abcdefgh\r\nab\r\nabcdefgh";
/// A table whose middle row is two wide characters: columns 1 and 3 are
/// their right halves.
const WIDE: &[u8] = "abcdefgh\r\n漢字\r\nabcdefgh".as_bytes();

fn at(line: usize, col: u16) -> Pos {
    Pos { line, col }
}

/// Where `motion` takes the cursor at `from` of a rectangle that began at
/// the top left of a 12-column copy of `output`.
fn moved(output: &[u8], keys: ModeKeys, from: (usize, u16), motion: Motion) -> Pos {
    let mut c = rect_of(12, output, keys, (0, 0), from);
    c.motion(motion, &ctx(3, keys));
    c.cursor()
}

/// The characters drawn as selected on row `row` of a 12 by 3 view of `c`,
/// with no blanks at the end, after checking that both halves of a wide one
/// are drawn alike.
fn drawn(c: &CopyMode, row: usize, keys: ModeKeys) -> String {
    let look = Look::default();
    let shown = c.snapshot(Size::new(12, 3), TermModes::default(), &look, keys);
    let cells = &shown.cells[row * 12..][..12];
    for pair in cells.windows(2) {
        if pair[1].width == CellWidth::WideSpacer {
            assert_eq!(pair[0].bg, pair[1].bg, "both halves of {}", pair[0].ch);
        }
    }
    let text: String = cells
        .iter()
        .filter(|cell| cell.bg == look.mode.bg && cell.width != CellWidth::WideSpacer)
        .map(|cell| cell.ch)
        .collect();
    text.trim_end().to_owned()
}

#[test]
fn a_short_line_does_not_narrow_a_rectangle() {
    for (keys, row) in [(ModeKeys::Vi, "cdefg"), (ModeKeys::Emacs, "cdef")] {
        let k = ctx(3, keys);
        let mut c = rect_of(12, TABLE, keys, (0, 2), (0, 6));
        for line in [1, 2] {
            c.motion(Motion::CursorDown, &k);
            assert_eq!(c.cursor(), at(line, 6), "{keys:?}");
        }
        assert_eq!(
            c.selection_text(keys, usize::MAX),
            format!("{row}\n\n{row}")
        );
        c.motion(Motion::CursorUp, &k);
        assert_eq!(c.cursor(), at(1, 6), "{keys:?}");
        c.act_at(at(1, 9), AtCell::Move, &k);
        assert_eq!(c.cursor(), at(1, 9), "a drag, {keys:?}");
    }
}

#[test]
fn scrolling_keeps_a_rectangles_column() {
    for (table, col) in [(TABLE, 6), (WIDE, 3)] {
        let output = [table; 4].join(&b"\r\n"[..]);
        for keys in KEYS {
            let k = ctx(3, keys);
            let mut c = copy_of(12, 3, 100, &output);
            c.motion(Motion::HistoryTop, &k);
            c.begin_selection();
            c.set_rect(true);
            c.move_to(at(0, col), &k);
            c.motion(Motion::ScrollDown, &k);
            assert_eq!((c.top(), c.cursor()), (1, at(1, col)), "{keys:?}");
        }
    }
}

#[test]
fn left_and_right_in_a_rectangle_use_the_whole_width() {
    for keys in KEYS {
        let k = ctx(3, keys);
        let mut c = rect_of(12, TABLE, keys, (1, 1), (1, 1));
        c.act(CopyAction::Move(Motion::CursorRight), 11, &k, PERSON);
        assert_eq!(c.cursor(), at(1, 12), "{keys:?}");
        c.motion(Motion::CursorRight, &k);
        assert_eq!(c.cursor(), at(2, 0), "{keys:?}");
        c.motion(Motion::CursorLeft, &k);
        assert_eq!(c.cursor(), at(1, 2), "the end of the text, {keys:?}");
    }
}

#[test]
fn a_rectangle_keeps_the_last_column_on_full_and_wrapped_rows() {
    for keys in KEYS {
        let k = ctx(3, keys);
        let output = b"abcdefghijklmnop\r\nabcdefghijkl";
        let mut c = rect_of(12, output, keys, (2, 0), (2, 0));
        c.motion(Motion::EndOfLine, &k);
        assert_eq!(c.cursor(), at(2, 12), "{keys:?}");
        for line in [1, 0] {
            c.motion(Motion::CursorUp, &k);
            assert_eq!(c.cursor(), at(line, 12), "{keys:?}");
        }
        let text = c.selection_text(keys, usize::MAX);
        assert_eq!(text, "abcdefghijkl\nmnop\nabcdefghijkl", "{keys:?}");
        let look = Look::default();
        let shown = c.snapshot(Size::new(12, 3), TermModes::default(), &look, keys);
        assert_eq!((shown.cursor.row, shown.cursor.col), (0, 11), "{keys:?}");
        c.motion(Motion::EndOfLine, &k);
        assert_eq!(c.cursor(), at(1, 12), "the logical line's end, {keys:?}");
    }
}

#[test]
fn word_motions_in_a_rectangle_ignore_the_blanks_past_the_text() {
    let wrapped: &[u8] = b"abcdefghijklmnop xy";
    for (keys, end) in [(ModeKeys::Vi, 7), (ModeKeys::Emacs, 8)] {
        for (output, from, motion, to) in [
            (TABLE, (1, 6), Motion::NextWord, (2, 0)),
            (TABLE, (1, 6), Motion::NextWordEnd, (2, end)),
            (TABLE, (1, 6), Motion::PreviousWord, (1, 0)),
            (TABLE, (2, 0), Motion::NextWord, (2, end)),
            (TABLE, (2, 10), Motion::NextWord, (2, 10)),
            (TABLE, (2, 10), Motion::NextWordEnd, (2, 10)),
            (TABLE, (0, 0), Motion::HistoryBottom, (2, end)),
            (wrapped, (0, 12), Motion::NextWord, (1, 5)),
        ] {
            let got = moved(output, keys, from, motion);
            assert_eq!(got, at(to.0, to.1), "{motion:?} from {from:?}, {keys:?}");
        }
    }
}

#[test]
fn a_line_of_wide_characters_does_not_narrow_a_rectangle() {
    for (keys, row) in [(ModeKeys::Vi, "abcd"), (ModeKeys::Emacs, "abc")] {
        let k = ctx(3, keys);
        let mut c = rect_of(12, WIDE, keys, (0, 0), (0, 3));
        for line in [1, 2] {
            c.motion(Motion::CursorDown, &k);
            assert_eq!(c.cursor(), at(line, 3), "{keys:?}");
        }
        let text = c.selection_text(keys, usize::MAX);
        assert_eq!(text, format!("{row}\n漢字\n{row}"), "{keys:?}");
        c.act_at(at(1, 1), AtCell::Move, &k);
        assert_eq!(c.cursor(), at(1, 1), "a drag, {keys:?}");
    }
}

#[test]
fn a_wide_character_is_in_a_rectangle_when_its_left_half_is() {
    let size = Size::new(12, 3);
    for (anchor, cursor, vi, emacs) in [
        (0, 1, "漢", "漢"),
        (1, 1, "", ""),
        (1, 2, "字", ""),
        (2, 3, "字", "字"),
        (3, 3, "", ""),
        (3, 1, "字", "字"),
    ] {
        for (keys, want) in [(ModeKeys::Vi, vi), (ModeKeys::Emacs, emacs)] {
            let case = format!("{anchor} to {cursor}, {keys:?}");
            let c = rect_of(12, WIDE, keys, (0, anchor), (1, cursor));
            let text = c.selection_text(keys, usize::MAX);
            assert_eq!(text.split_once('\n').unwrap().1, want, "copied, {case}");
            assert_eq!(drawn(&c, 1, keys), want, "drawn, {case}");
            let shown = c.snapshot(size, TermModes::default(), &Look::default(), keys);
            assert_eq!((shown.cursor.row, shown.cursor.col), (1, cursor), "{case}");
        }
    }
}

#[test]
fn copying_to_the_lines_end_keeps_the_wide_character_the_cursor_is_on() {
    let output = "abcdefgh\r\n漢字a".as_bytes();
    for keys in KEYS {
        for (col, want) in [(1, "漢字a"), (2, "字a"), (3, "字a"), (4, "a")] {
            let c = rect_of(12, output, keys, (0, 0), (1, col));
            assert_eq!(c.cursor(), at(1, col), "{keys:?}");
            assert_eq!(c.end_of_line_text(usize::MAX), want, "{col}, {keys:?}");
        }
    }
}

#[test]
fn motions_from_the_right_half_of_a_wide_character_in_a_rectangle() {
    use Motion::{CursorLeft, CursorRight, HistoryBottom, NextWord, NextWordEnd, PreviousWord};
    let last: &[u8] = "abcdefgh\r\nabcdefgh\r\n漢字".as_bytes();
    let first: &[u8] = "漢字\r\nabcdefgh".as_bytes();
    for (output, from, motion, vi, emacs) in [
        (WIDE, (1, 4), CursorLeft, (1, 3), (1, 3)),
        (WIDE, (1, 3), CursorLeft, (1, 1), (1, 1)),
        (WIDE, (1, 1), CursorLeft, (0, 8), (0, 8)),
        (first, (0, 1), CursorLeft, (0, 0), (0, 0)),
        (WIDE, (1, 1), CursorRight, (1, 2), (1, 2)),
        (WIDE, (1, 3), CursorRight, (1, 4), (1, 4)),
        (WIDE, (1, 1), NextWord, (2, 0), (2, 0)),
        (WIDE, (1, 1), NextWordEnd, (1, 3), (1, 4)),
        (WIDE, (1, 3), NextWordEnd, (2, 7), (1, 4)),
        (WIDE, (1, 1), PreviousWord, (1, 0), (1, 0)),
        (WIDE, (1, 3), PreviousWord, (1, 0), (1, 0)),
        (last, (0, 0), HistoryBottom, (2, 2), (2, 4)),
    ] {
        for (keys, to) in [(ModeKeys::Vi, vi), (ModeKeys::Emacs, emacs)] {
            let got = moved(output, keys, from, motion);
            assert_eq!(got, at(to.0, to.1), "{motion:?} from {from:?}, {keys:?}");
        }
    }
}

#[test]
fn the_cursor_leaves_a_right_half_when_a_rectangle_ends() {
    for (name, vi, emacs) in [
        ("rectangle-off", 2, 2),
        ("rectangle-toggle", 2, 2),
        ("clear-selection", 2, 2),
        ("select-line", 2, 2),
        ("select-word", 2, 4),
    ] {
        for (keys, col) in [(ModeKeys::Vi, vi), (ModeKeys::Emacs, emacs)] {
            let mut c = rect_of(12, WIDE, keys, (0, 0), (1, 3));
            let action = CopyAction::from_name(name).unwrap();
            c.act(action, 1, &ctx(3, keys), PERSON);
            assert_eq!(c.cursor(), at(1, col), "{name}, {keys:?}");
        }
    }
}

#[test]
fn other_end_keeps_a_rectangles_end_past_the_text() {
    for keys in KEYS {
        for (output, col) in [(TABLE, 6), (WIDE, 3)] {
            let k = ctx(3, keys);
            let mut c = rect_of(12, output, keys, (0, 2), (1, col));
            c.other_end(&k);
            assert_eq!(c.cursor(), at(0, 2), "{keys:?}");
            c.other_end(&k);
            assert_eq!(c.cursor(), at(1, col), "{keys:?}");
        }
    }
}

#[test]
fn the_setting_without_a_selection_frees_no_cursor() {
    for (keys, col) in [(ModeKeys::Vi, 1), (ModeKeys::Emacs, 2)] {
        let k = ctx(3, keys);
        let mut c = copy_of(12, 3, 0, TABLE);
        c.set_rect(true);
        c.move_to(at(0, 6), &k);
        c.motion(Motion::CursorDown, &k);
        assert_eq!(c.cursor(), at(1, col), "{keys:?}");
    }
}

#[test]
fn the_cursor_goes_back_to_the_text_when_a_rectangle_ends() {
    for (keys, end) in [(ModeKeys::Vi, 1), (ModeKeys::Emacs, 2)] {
        for name in [
            "rectangle-off",
            "rectangle-toggle",
            "clear-selection",
            "select-line",
            "select-word",
        ] {
            let mut c = rect_of(12, TABLE, keys, (0, 2), (1, 6));
            let action = CopyAction::from_name(name).unwrap();
            c.act(action, 1, &ctx(3, keys), PERSON);
            assert_eq!(c.cursor(), at(1, end), "{name}, {keys:?}");
        }
    }
}

#[test]
fn select_word_past_the_text_takes_the_lines_last_word_under_vi_keys() {
    let mut c = rect_of(12, TABLE, ModeKeys::Vi, (0, 2), (1, 6));
    c.act(CopyAction::SelectWord, 1, &ctx(3, ModeKeys::Vi), PERSON);
    assert_eq!(c.selection_text(ModeKeys::Vi, usize::MAX), "ab");
}

#[test]
fn other_end_brings_the_cursor_back_once_the_rectangle_is_off() {
    for (keys, end) in [(ModeKeys::Vi, 1), (ModeKeys::Emacs, 2)] {
        for off in ["rectangle-off", "rectangle-toggle"] {
            let mut c = rect_of(12, TABLE, keys, (0, 2), (1, 6));
            for name in ["other-end", off, "other-end"] {
                let action = CopyAction::from_name(name).unwrap();
                c.act(action, 1, &ctx(3, keys), PERSON);
            }
            assert_eq!(c.cursor(), at(1, end), "{off}, {keys:?}");
        }
    }
}

#[test]
fn other_end_moves_an_entry_cursor_past_the_text_only_with_a_selection() {
    for (keys, end) in [(ModeKeys::Vi, 1), (ModeKeys::Emacs, 2)] {
        let k = ctx(3, keys);
        let mut c = copy_of(12, 3, 0, b"abcdefgh\r\nab");
        c.other_end(&k);
        assert_eq!(c.cursor(), at(1, 2), "no selection, {keys:?}");
        c.begin_selection();
        c.motion(Motion::CursorUp, &k);
        c.other_end(&k);
        assert_eq!(c.cursor(), at(1, end), "{keys:?}");
    }
}

#[test]
fn a_drag_with_the_setting_on_anchors_at_the_pointer() {
    for (output, pointer, free, vi, emacs) in [
        (TABLE, 6, 6, 1, 2),
        (TABLE, 40, 12, 1, 2),
        (WIDE, 3, 3, 2, 2),
    ] {
        for (keys, in_text) in [(ModeKeys::Vi, vi), (ModeKeys::Emacs, emacs)] {
            for (setting, col) in [(true, free), (false, in_text)] {
                let mut c = copy_of(12, 3, 0, output);
                c.set_rect(setting);
                for selected in [false, true] {
                    c.act_at(at(1, pointer), AtCell::BeginSelection, &ctx(3, keys));
                    let anchor = c.selection().map(|s| s.anchor);
                    let case = format!("{pointer}, {keys:?}, {setting}, {selected}");
                    assert_eq!(anchor, Some(at(1, col)), "{case}");
                    assert_eq!(c.cursor(), at(1, col), "{case}");
                }
            }
        }
    }
}

#[test]
fn an_anchor_on_a_right_half_leaves_its_character_out_once_the_rectangle_is_off() {
    for (keys, last) in [(ModeKeys::Vi, "ab"), (ModeKeys::Emacs, "a")] {
        let k = ctx(3, keys);
        let mut c = copy_of(12, 3, 0, WIDE);
        c.set_rect(true);
        c.act_at(at(1, 3), AtCell::BeginSelection, &k);
        c.act_at(at(2, 1), AtCell::Move, &k);
        c.act(CopyAction::Rect(RectChange::Off), 1, &k, PERSON);
        assert_eq!(c.selection_text(keys, usize::MAX), format!("\n{last}"));
        assert_eq!(drawn(&c, 1, keys), "", "{keys:?}");
        assert_eq!(drawn(&c, 2, keys), last, "{keys:?}");
    }
}
