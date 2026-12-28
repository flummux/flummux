//! How far the cursor goes while a rectangle is selected.

use flummux_config::ModeKeys;
use flummux_protocol::{Size, TermModes};

use super::tests::{PERSON, copy_of, ctx, rect_of};
use super::{AtCell, CopyAction, Motion, Pos};
use crate::render::Look;

const KEYS: [ModeKeys; 2] = [ModeKeys::Vi, ModeKeys::Emacs];
/// A table whose middle row is short.
const TABLE: &[u8] = b"abcdefgh\r\nab\r\nabcdefgh";

fn at(line: usize, col: u16) -> Pos {
    Pos { line, col }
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
    let output = [TABLE; 4].join(&b"\r\n"[..]);
    for keys in KEYS {
        let k = ctx(3, keys);
        let mut c = copy_of(12, 3, 100, &output);
        c.motion(Motion::HistoryTop, &k);
        c.begin_selection();
        c.set_rect(true);
        c.move_to(at(0, 6), &k);
        c.motion(Motion::ScrollDown, &k);
        assert_eq!((c.top(), c.cursor()), (1, at(1, 6)), "{keys:?}");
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
            let mut c = rect_of(12, output, keys, (0, 0), from);
            c.motion(motion, &ctx(3, keys));
            assert_eq!(
                c.cursor(),
                at(to.0, to.1),
                "{motion:?} from {from:?}, {keys:?}"
            );
        }
    }
}

#[test]
fn a_rectangle_passes_a_line_of_wide_characters() {
    for keys in KEYS {
        for (col, below) in [(6, 6), (3, 2)] {
            let mut c = rect_of(12, "abcdefgh\r\n漢字".as_bytes(), keys, (0, 0), (0, col));
            c.motion(Motion::CursorDown, &ctx(3, keys));
            assert_eq!(c.cursor(), at(1, below), "{keys:?}");
        }
    }
}

#[test]
fn other_end_keeps_a_rectangles_end_past_the_text() {
    for keys in KEYS {
        let k = ctx(3, keys);
        let mut c = rect_of(12, TABLE, keys, (0, 2), (1, 6));
        c.other_end(&k);
        assert_eq!(c.cursor(), at(0, 2), "{keys:?}");
        c.other_end(&k);
        assert_eq!(c.cursor(), at(1, 6), "{keys:?}");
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
