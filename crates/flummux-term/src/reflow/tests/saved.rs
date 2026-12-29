//! X50: a width change moves the saved cursor with its character, as it moves
//! the cursor, where alacritty and tmux keep its row. X51: with nothing saved
//! a restore goes home, wherever lines moved.

use crate::testing::{at, cell, rows, term};
use crate::{Config, Size, Terminal};

/// A terminal of `sizes[0]` fed `before`, resized to each later size, then
/// told to restore the cursor and fed `after`.
fn restored(sizes: &[(u16, u16)], before: &str, after: &str) -> Terminal {
    let mut t = term(sizes[0].0, sizes[0].1, before.as_bytes());
    for &(cols, rows) in &sizes[1..] {
        t.resize(Size::new(cols, rows));
    }
    t.feed(format!("\x1b8{after}").as_bytes());
    t
}

/// X51: alacritty moves the home of a restore with the lines.
#[test]
fn x51_with_nothing_saved_a_restore_goes_home_after_lines_moved() {
    let t = restored(&[(10, 3), (10, 4)], "r0\r\nr1\r\nr2\r\nr3", "x");
    assert_eq!(rows(&t), ["x0", "r1", "r2", "r3"]);
    let t = restored(&[(5, 3), (10, 3)], "h1\r\nh2\r\nabcdefg\r\n$", "x");
    assert_eq!(rows(&t), ["x2", "abcdefg", "$"]);
}

#[test]
fn x50_a_wrap_saved_at_a_full_row_is_taken_back_by_widening() {
    for enter in ["", "\x1b[?1049h\x1b[H"] {
        for (cols, wider, text, end) in [
            (5, 10, "abcde", "abcdeX"),
            (3, 5, "abc", "abcX"),
            (3, 4, "abc", "abcX"),
            // With wrap mode off the cursor is on the last character.
            (5, 10, "\x1b[?7labcde", "abcdX"),
            (1, 4, "\x1b[?7l中", "X"),
        ] {
            let before = format!("{enter}{text}\x1b7");
            let t = restored(&[(cols, 3), (wider, 3)], &before, "X");
            assert_eq!(rows(&t), [end, "", ""], "{before:?} {cols} to {wider}");
        }
    }
}

#[test]
fn x50_the_saved_cursor_moves_with_its_line() {
    for (sizes, before, end) in [
        // The line above rejoins, or wraps.
        (
            &[(5, 4), (10, 4)][..],
            "abcdefg\r\n$ \x1b7",
            ["abcdefg", "$ X", "", ""],
        ),
        (
            &[(10, 4), (5, 4)],
            "abcdefg\r\n$ \x1b7",
            ["abcde", "fg", "$ X", ""],
        ),
        // Its own line does.
        (&[(5, 4), (10, 4)], "abcdefg\x1b7", ["abcdefgX", "", "", ""]),
        (
            &[(10, 4), (5, 4)],
            "abcdefg\x1b7\r\nz",
            ["abcde", "fgX", "z", ""],
        ),
        // Rows and columns change at once.
        (
            &[(5, 4), (10, 2)],
            "abcdefg\r\n$ \x1b7\r\nz",
            ["$ X", "z", "", ""],
        ),
        // There and back.
        (
            &[(10, 4), (4, 4), (7, 4), (10, 4)],
            "abcdefg\r\n$ \x1b7",
            ["abcdefg", "$ X", "", ""],
        ),
        // Exactly full at the narrower width, and back.
        (
            &[(10, 4), (5, 4), (10, 4)],
            "abcde\x1b7\r\nz",
            ["abcdeX", "z", "", ""],
        ),
    ] {
        let mut shown = rows(&restored(sizes, before, "X"));
        shown.resize(4, String::new());
        assert_eq!(shown, end, "{sizes:?} {before:?}");
    }
}

#[test]
fn x50_a_saved_cursor_with_no_cell_of_its_own_stays_near_its_text() {
    for (sizes, before, end) in [
        // Right of its text, past the new width: the last column.
        (
            &[(10, 4), (5, 4)][..],
            "abc\x1b[1;9H\x1b7\x1b[3;1Hz",
            ["abc X", "", "z", ""],
        ),
        // Just right of the new last column: it waits to wrap, as after a
        // character there, and has its place back when the pane is widened.
        (
            &[(10, 4), (5, 4)],
            "abc\x1b[1;6H\x1b7\x1b[2;1Hzzz\x1b[3;1H",
            ["abc", "Xzz", "", ""],
        ),
        (
            &[(10, 4), (5, 4), (10, 4)],
            "abc\x1b[1;6H\x1b7\x1b[2;1Hzzz\x1b[3;1H",
            ["abc  X", "zzz", "", ""],
        ),
        // On a blank row the join takes away: the end of the joined line.
        (
            &[(4, 4), (5, 4)],
            "abcde\x1b[2;4H\x1b7\x1b[3;1Hz",
            ["abcdX", "z", "", ""],
        ),
        // On a blank row under the cursor that gives way (X46): the last row.
        (
            &[(10, 4), (5, 4)],
            "0123456789\r\n$ \x1b[4;3H\x1b7\x1b[2;3H",
            ["01234", "56789", "$", "  X"],
        ),
        // Its line went into history: the top left.
        (
            &[(10, 4), (2, 4)],
            "abcdefghij\x1b[1;3H\x1b7\x1b[4;1Hz",
            ["Xj", "", "", "z"],
        ),
    ] {
        assert_eq!(rows(&restored(sizes, before, "X")), end, "{before:?}");
    }
}

#[test]
fn x50_with_no_history_a_saved_cursor_whose_line_is_dropped_goes_to_the_top_left() {
    let mut t = Terminal::new(Size::new(6, 3), Config { history: 0 });
    t.feed(b"abcdef\x1b[1;4H\x1b7\r\nghijkl\r\nmnopqr");
    t.resize(Size::new(2, 3));
    t.feed(b"\x1b8");
    assert_eq!(rows(&t), ["mn", "op", "qr"]);
    assert_eq!(at(&t), (0, 0));
}

#[test]
fn x50_the_primary_saved_cursor_moves_behind_the_alternate_screen() {
    for (before, end) in [
        ("abcdefg\r\n$ ", ["abcdefg", "$ X", "", ""]),
        // A wrap pending, with wrap mode on and off.
        ("abcde", ["abcdeX", "", "", ""]),
        ("\x1b[?7labcde", ["abcdX", "", "", ""]),
    ] {
        for mode in [47, 1049] {
            let mut t = term(
                5,
                4,
                format!("{before}\x1b7\x1b[?{mode}h\x1b[Halt").as_bytes(),
            );
            t.resize(Size::new(10, 4));
            t.feed(format!("\x1b[?{mode}l\x1b8X").as_bytes());
            assert_eq!(rows(&t), end, "{before:?} {mode}");
        }
    }
}

/// The alternate screen is cut, so its saved cursor keeps its row. A narrower
/// width keeps its wrap as it was, but only for a row printed with wrap mode
/// on. A saved cursor that is not waiting to wrap stops at the last column, as
/// DECRC does in tmux.
#[test]
fn x50_narrowing_the_alternate_screen_only_clamps_its_saved_cursor() {
    for (text, end) in [
        ("abcde", ["abc", "X", ""]),
        ("abcd", ["abX", "", ""]),
        ("\x1b[?7labcde", ["abX", "", ""]),
    ] {
        let before = format!("\x1b[?1049h\x1b[H{text}\x1b7");
        let t = restored(&[(5, 3), (3, 3)], &before, "\x1b[?7hX");
        assert_eq!(rows(&t), end, "{text:?}");
    }
}

/// On every cell of a screen, at every pair of widths: saving moves nothing
/// else, and a restore lands on the character while it is on screen.
#[test]
fn x50_a_saved_cursor_stays_on_its_character_at_every_width() {
    let text = "abcdefg\r\nhi\r\njklmnopqrstu\r\n中v文wx\r\ny";
    for (enter, cols) in ["", "\x1b[?1049h\x1b[H"]
        .iter()
        .flat_map(|&enter| (1..=13).map(move |cols| (enter, cols)))
    {
        let before = format!("{enter}{text}");
        let shown = term(cols, 6, before.as_bytes());
        for (row, col) in (0..6).flat_map(|row| (0..cols).map(move |col| (row, col))) {
            let ch = cell(&shown, row, col).ch;
            let goto = format!("\x1b[{};{}H", row + 1, col + 1);
            for to in 1..=13 {
                let resized = |save: &str| {
                    let mut t = term(cols, 6, format!("{before}{goto}{save}\x1b[5;1H").as_bytes());
                    t.resize(Size::new(to, 6));
                    t
                };
                let (plain, mut t) = (resized(""), resized("\x1b7"));
                assert_eq!(rows(&t), rows(&plain));
                assert_eq!(at(&t), at(&plain));
                assert_eq!(t.scroll_position(), plain.scroll_position());
                if ch == ' ' {
                    continue;
                }
                t.feed(b"\x1b8");
                let (row, col) = at(&t);
                if rows(&t).concat().contains(ch) {
                    assert_eq!(cell(&t, row, col).ch, ch, "{cols} to {to}, {enter:?}");
                } else if enter.is_empty() {
                    assert_eq!((row, col), (0, 0), "{ch:?}, {cols} to {to}");
                }
            }
        }
    }
}
