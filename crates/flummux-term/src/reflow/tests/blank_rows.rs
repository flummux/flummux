//! X46: the rows that narrowing adds take the blank rows under the cursor
//! before any line goes into history, where alacritty and tmux put the top
//! rows into history first.

use crate::testing::{at, rows, term};
use crate::{Config, Size, Terminal};

/// A prompt with one at the right edge of `cols` columns, as zsh draws it
/// and draws it again after a resize: from its first row, clearing all below.
fn prompt(cols: u16) -> Vec<u8> {
    let right = usize::from(cols) - 3;
    format!("\r\x1b[J> {:>right$}\r\x1b[2C", "flummux -> main").into_bytes()
}

/// The steps of issue #404.
#[test]
fn x46_a_prompt_drawn_again_after_narrowing_leaves_no_copy() {
    let mut t = term(60, 20, &prompt(60));
    t.resize(Size::new(58, 20));
    assert_eq!(t.scroll_position(), (0, 0));
    t.feed(&prompt(58));
    t.resize(Size::new(58, 19));
    t.resize(Size::new(58, 20));
    let shown = rows(&t);
    assert!(shown[0].starts_with("> ") && shown[0].ends_with("flummux -> main"));
    assert!(shown[1..].iter().all(String::is_empty), "{shown:?}");
    assert_eq!(at(&t), (0, 2));
    assert_eq!(t.scroll_position(), (0, 0));
}

/// What `bytes` on a 10 x 4 screen leave after narrowing to 5 columns: the
/// rows, the cursor and the lines of history.
fn narrowed(bytes: &str) -> (Vec<String>, (u16, u16), usize) {
    let mut t = term(10, 4, bytes.as_bytes());
    t.resize(Size::new(5, 4));
    (rows(&t), at(&t), t.scroll_position().1)
}

#[test]
fn x46_only_blank_rows_under_the_cursor_make_room() {
    for (bytes, shown, cursor, history) in [
        // Room for all, for some and for none of the added rows.
        ("0123456789\r\n$ ", ["01234", "56789", "$", ""], (2, 2), 0),
        (
            "0123456789abcdefghij\r\n$ ",
            ["56789", "abcde", "fghij", "$"],
            (3, 2),
            1,
        ),
        (
            "a\r\nb\r\n0123456789\r\n$ ",
            ["b", "01234", "56789", "$"],
            (3, 2),
            1,
        ),
        // Text under the cursor moves down with it.
        (
            "0123456789\r\n$ \r\nunder\x1b[2;3H",
            ["01234", "56789", "$", "under"],
            (2, 2),
            0,
        ),
        // Blank rows above the cursor stay.
        ("0123456789\x1b[4;1H", ["56789", "", "", ""], (3, 0), 1),
        // A coloured row at the bottom is not blank, and splits too.
        (
            "\x1b[4;1H\x1b[44m\x1b[K\x1b[m\x1b[H0123456789\r\n$ ",
            ["$", "", "", ""],
            (0, 2),
            2,
        ),
    ] {
        let shown = shown.map(str::to_owned).to_vec();
        assert_eq!(narrowed(bytes), (shown, cursor, history), "{bytes:?}");
    }
}

#[test]
fn x46_a_cursor_on_the_top_row_stays_on_its_character() {
    let mut t = term(10, 4, b"0123456789\x1b[1;4H");
    t.resize(Size::new(4, 4));
    assert_eq!(rows(&t), ["0123", "4567", "89", ""]);
    assert_eq!(at(&t), (0, 3));
}

#[test]
fn x46_a_wrap_pending_at_the_end_of_a_split_line_is_kept() {
    let mut t = term(10, 4, b"0123456789");
    t.resize(Size::new(5, 4));
    assert_eq!(at(&t), (1, 4));
    t.feed(b"x");
    assert_eq!(rows(&t), ["01234", "56789", "x", ""]);
}

#[test]
fn x46_narrowing_with_no_history_loses_no_text_while_blank_rows_are_left() {
    let mut t = Terminal::new(Size::new(10, 4), Config { history: 0 });
    t.feed(b"abc     ");
    for cols in [5, 3, 10] {
        t.resize(Size::new(cols, 4));
    }
    assert_eq!(rows(&t), ["abc", "", "", ""]);
    assert_eq!(at(&t), (0, 8));
}

#[test]
fn x46_a_line_split_and_joined_many_times_ends_where_it_began() {
    let mut t = term(10, 5, b"abcdefghijABCDEFGHIJklmnopqrstKLMNO");
    for cols in [20, 7, 13, 4, 3, 9, 10] {
        t.resize(Size::new(cols, 5));
    }
    t.feed(b"!\r\nnext");
    assert_eq!(
        rows(&t),
        ["abcdefghij", "ABCDEFGHIJ", "klmnopqrst", "KLMNO!", "next"]
    );
    assert_eq!(at(&t), (4, 4));
    assert_eq!(t.scroll_position(), (0, 0));
}

#[test]
fn x46_a_scrolled_back_view_keeps_its_top_line() {
    let mut t = term(10, 4, b"a\r\nb\r\nc\r\n0123456789\r\nd\r\ne\x1b[3;1H\x1b[J");
    t.scroll(1);
    assert_eq!(rows(&t), ["b", "c", "0123456789", ""]);
    t.resize(Size::new(5, 4));
    assert_eq!(rows(&t), ["b", "c", "01234", "56789"]);
    assert_eq!(t.scroll_position(), (1, 2));
}

/// X46 does not change where such a cursor lands: that is #149.
#[test]
fn x46_a_cursor_pushed_off_the_top_keeps_its_column_in_the_split_line() {
    let mut t = term(10, 3, b"CURSORLINE\r\naaaaaaaaaa\r\nbbbbbbbbbb\x1b[1;4H");
    t.resize(Size::new(2, 3));
    assert_eq!(rows(&t), ["bb", "bb", "bb"]);
    assert_eq!(at(&t), (0, 1));
}

/// A width change keeps the saved cursor's row, whatever moves (#138).
#[test]
fn x46_the_saved_cursor_keeps_its_row_when_blank_rows_make_room() {
    let mut t = term(10, 4, b"0123456789\r\n$ \x1b7");
    t.resize(Size::new(5, 4));
    assert_eq!(at(&t), (2, 2));
    t.feed(b"\x1b8");
    assert_eq!(at(&t), (1, 2));
}
