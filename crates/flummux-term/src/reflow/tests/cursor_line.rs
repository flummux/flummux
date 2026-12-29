//! X53: narrowing keeps the cursor's own line on the screen. When no blank row
//! can make room, rows go from the bottom, as when a pane gets shorter, where
//! alacritty and tmux push the line into history and leave the cursor at the
//! top left, on other text.

use crate::testing::{at, cell, pads, rows, term};
use crate::{Config, Size, Terminal};

/// The screen of issue #149.
#[test]
fn x53_narrowing_keeps_the_cursor_on_its_line() {
    for history in [0, 100] {
        let mut t = Terminal::new(Size::new(10, 3), Config { history });
        t.feed(b"CURSORLINE\r\naaaaaaaaaa\r\nbbbbbbbbbb\x1b[1;3H");
        t.resize(Size::new(2, 3));
        assert_eq!(rows(&t), ["CU", "RS", "OR"]);
        assert_eq!(at(&t), (1, 0));
        assert_eq!(t.scroll_position(), (0, 0));
    }
}

/// A prompt with text at the right edge of `cols` columns, as a shell draws it
/// and draws it again after a resize: from its first row, clearing all below.
fn prompt(cols: usize) -> String {
    format!("\r\x1b[J>{:>1$}\r\x1b[2C", "flummux -> main", cols - 2)
}

/// The two cases of issue #149 that left half a prompt behind: a pane of one
/// row, and a menu that fills the rows under the prompt.
#[test]
fn x53_a_prompt_drawn_again_after_narrowing_leaves_no_half_of_it() {
    for (high, menu) in [(1, ""), (3, "\r\none\r\ntwo\x1b[1;3H")] {
        let mut t = term(20, high, format!("{}{menu}", prompt(20)).as_bytes());
        t.resize(Size::new(18, high));
        assert_eq!((at(&t), t.scroll_position()), ((0, 2), (0, 0)));
        t.feed(prompt(18).as_bytes());
        t.resize(Size::new(18, high + 2));
        let shown = rows(&t);
        assert_eq!(shown[0], format!(">{:>16}", "flummux -> main"));
        assert!(shown[1..].iter().all(String::is_empty), "{shown:?}");
    }
}

#[test]
fn x53_rows_are_cut_only_to_keep_the_cursors_line() {
    for (text, shown, cursor, history) in [
        // Rows above the line go into history before any is cut.
        (
            "t\r\n0123456789\r\nu\r\nv\x1b[2;3H",
            ["01234", "56789", "u", "v"],
            (0, 2),
            1,
        ),
        (
            "t\r\n0123456789\r\nABCDEFGHIJ\r\nv\x1b[2;3H",
            ["01234", "56789", "ABCDE", "FGHIJ"],
            (0, 2),
            1,
        ),
        // The line began on the row above the cursor's.
        (
            "0123456789abc\r\nABCDEFGHIJ\r\nv\x1b[2;2H",
            ["01234", "56789", "abc", "ABCDE"],
            (2, 1),
            0,
        ),
        // With no row under the cursor, the start of its line goes.
        (
            "0123456789abcdefghijABCDEFG",
            ["abcde", "fghij", "ABCDE", "FG"],
            (3, 2),
            2,
        ),
        // Blank rows go first, and text above them stays.
        (
            "0123456789\r\nu\x1b[1;3H",
            ["01234", "56789", "u", ""],
            (0, 2),
            0,
        ),
    ] {
        let mut t = term(10, 4, text.as_bytes());
        t.resize(Size::new(5, 4));
        assert_eq!(rows(&t), shown, "{text:?}");
        assert_eq!(
            (at(&t), t.scroll_position()),
            (cursor, (0, history)),
            "{text:?}"
        );
    }
}

/// The start of the cursor's line that was in history at the wider width goes
/// back there at a narrower one (X52), so no row is cut to keep it.
#[test]
fn x53_narrowing_in_steps_cuts_no_more_than_narrowing_at_once() {
    for widths in [&[2][..], &[3, 2], &[4, 3, 2]] {
        let mut t = term(5, 3, b"abcdefg\r\nX\r\nY\x1b[1;2H");
        for &cols in widths {
            t.resize(Size::new(cols, 3));
        }
        assert_eq!(rows(&t), ["ef", "g", "X"], "{widths:?}");
        assert_eq!((at(&t), t.scroll_position()), ((1, 0), (0, 2)));
    }
}

/// The rows that were cut leave blank ones when the pane gets wider, in one
/// step or in several (X52).
#[test]
fn x53_widening_after_a_cut_brings_no_history_onto_the_screen() {
    let mut t = term(10, 3, b"h\r\n0123456789\r\nABCDEFGHIJ\r\nv\x1b[1;3H");
    t.resize(Size::new(5, 3));
    assert_eq!(rows(&t), ["01234", "56789", "ABCDE"]);
    t.resize(Size::new(10, 3));
    assert_eq!(rows(&t), ["0123456789", "ABCDE", ""]);
    assert_eq!((at(&t), t.scroll_position()), ((0, 2), (0, 1)));

    let mut t = term(5, 2, b"aa\r\nbbbbbbb\x1b[1;4H");
    for cols in [3, 2, 5] {
        t.resize(Size::new(cols, 2));
    }
    assert_eq!(rows(&t), ["bbbb", ""]);
    assert_eq!((at(&t), t.scroll_position()), ((0, 3), (0, 1)));
}

/// A line cut in the middle ends there: text typed below does not join it,
/// nor does padding for a cut wide character come back (X17, X31).
#[test]
fn x53_a_line_cut_in_the_middle_ends_there() {
    for (line, kept) in [("ABCDEFGHIJ", "ABCDE"), ("ABCD中EFGH", "ABCD")] {
        let mut t = term(10, 3, format!("0123456789\r\n{line}\x1b[1;3H").as_bytes());
        t.resize(Size::new(5, 3));
        assert_eq!(rows(&t), ["01234", "56789", kept]);
        assert!(!pads(&t, 2), "{line}");
        t.resize(Size::new(5, 4));
        t.feed(b"\x1b[4;1Hxyz");
        t.resize(Size::new(20, 4));
        assert_eq!(rows(&t), ["0123456789", kept, "xyz", ""]);
    }
}

/// X50: a saved cursor whose text was cut goes to the top left.
#[test]
fn x53_a_saved_cursor_on_a_row_that_was_cut_goes_to_the_top_left() {
    let mut t = term(10, 2, b"0123456789\r\nabc\x1b7\x1b[1;3H");
    t.resize(Size::new(5, 2));
    assert_eq!(rows(&t), ["01234", "56789"]);
    t.feed(b"\x1b8");
    assert_eq!(at(&t), (0, 0));
}

/// The character the cursor of `t` is on.
fn under_cursor(t: &Terminal) -> char {
    let (row, col) = at(t);
    cell(t, row, col).ch
}

/// On every cell of a screen, at every two narrower widths one after another,
/// with text above it that rejoins and blank rows below it, and without.
#[test]
fn x53_the_cursor_stays_on_its_character_at_every_narrower_width() {
    for text in [
        "abcdefg\r\nhi\r\njklmnopqrstu\r\n中v文wx\r\ny",
        "0\r\n1\r\n2\r\nABCDEFGHIJKLMNOPQRS\r\nabcd中efghij\r\nt\r\n\n\n\x1b[H",
    ] {
        let widths = (3..=13).flat_map(|cols| (2..cols).map(move |first| (cols, first)));
        for (cols, first) in widths {
            for (row, col) in (0..6).flat_map(|row| (0..first).map(move |col| (row, col))) {
                let start = || {
                    let mut t = term(cols, 6, text.as_bytes());
                    t.resize(Size::new(first, 6));
                    t.feed(format!("\x1b[{};{}H", row + 1, col + 1).as_bytes());
                    t
                };
                let ch = under_cursor(&start());
                for to in (1..first).filter(|_| ch != ' ') {
                    let mut t = start();
                    t.resize(Size::new(to, 6));
                    assert_eq!(under_cursor(&t), ch, "{cols} to {first} to {to}");
                }
            }
        }
    }
}
