use flummux_protocol::Color;

use crate::testing::{at, cell, rows, term};
use crate::{Config, Size, Terminal};

/// Asserts no view row of `t` keeps a background colour.
fn no_background(t: &Terminal) {
    for row in 0..t.size().rows {
        assert!(
            t.view_row(row).iter().all(|c| c.bg == Color::Default),
            "row {row} keeps a background"
        );
    }
}

#[test]
fn widening_rejoins_a_wrapped_line() {
    let mut t = term(5, 3, b"abcdefg");
    t.resize(Size::new(10, 3));
    assert_eq!(rows(&t), ["abcdefg", "", ""]);
    assert_eq!(at(&t), (0, 7));
}

#[test]
fn narrowing_wraps_a_line_and_the_cursor_follows() {
    let mut t = term(10, 3, b"\r\n\r\nabcdefg");
    t.resize(Size::new(4, 3));
    assert_eq!(rows(&t), ["", "abcd", "efg"]);
    assert_eq!(at(&t), (2, 3));
}

#[test]
fn a_wide_character_that_no_longer_fits_moves_down_and_leaves_padding() {
    let mut t = term(10, 3, "\r\n\r\nabc中".as_bytes());
    t.resize(Size::new(4, 3));
    assert_eq!(rows(&t), ["", "abc", "中"]);
    t.resize(Size::new(10, 3));
    assert_eq!(rows(&t), ["", "", "abc中"]);
    assert_eq!(at(&t), (2, 5));
}

#[test]
fn x20_padding_left_by_a_wide_character_does_not_move_the_cursor_back() {
    let mut t = term(10, 3, "\r\nabc中Z".as_bytes());
    t.resize(Size::new(4, 3));
    assert_eq!(rows(&t), ["abc", "中 Z", ""]);
    assert_eq!(at(&t), (1, 3));
    t.feed(b"Q");
    assert_eq!(rows(&t)[1], "中 ZQ");
}

#[test]
fn x20_a_cursor_on_the_wide_character_moves_down_with_it() {
    let mut t = term(10, 3, "\r\nabc中Z\x1b[2;4H".as_bytes());
    t.resize(Size::new(4, 3));
    assert_eq!(at(&t), (1, 0));
    assert_eq!(cell(&t, 1, 0).ch, '中');
}

#[test]
fn x20_a_cursor_on_a_fragment_carried_onto_the_next_line_moves_with_it() {
    let mut t = term(5, 4, b"\x1b[3;1Habcdefg\x1b[3;5H");
    t.resize(Size::new(3, 4));
    assert_eq!(rows(&t), ["", "abc", "def", "g"]);
    assert_eq!(at(&t), (2, 1));
}

#[test]
fn a_cursor_on_the_continuation_still_moves_by_the_carried_fragment() {
    let mut t = term(5, 4, b"\x1b[3;1Habcdefg\x1b[4;2H");
    t.resize(Size::new(3, 4));
    assert_eq!(rows(&t), ["", "abc", "def", "g"]);
    assert_eq!(at(&t), (3, 0));
}

#[test]
fn x16_widening_keeps_rows_below_the_cursor() {
    let mut t = term(
        10,
        3,
        b"h1\r\nh2\r\nh3\r\n\x1b[2J\x1b[Haaaaaaaaaabbbbbbbbbb\x1b[3;1Hzz\x1b[2;4H",
    );
    t.resize(Size::new(15, 3));
    assert_eq!(rows(&t), ["aaaaaaaaaabbbbb", "bbbbb", "zz"]);
    assert_eq!(at(&t), (0, 13));
}

#[test]
fn widening_drops_blank_rows_below_the_cursor_to_pull_history_down() {
    let mut t = term(
        10,
        3,
        b"h1\r\nh2\r\nh3\r\n\x1b[2J\x1b[Haaaaaaaaaabbbbbbbbbb\x1b[2;4H",
    );
    t.resize(Size::new(15, 3));
    assert_eq!(rows(&t), ["h3", "aaaaaaaaaabbbbb", "bbbbb"]);
    assert_eq!(at(&t), (1, 13));
}

#[test]
fn resize_while_scrolled_keeps_the_view_in_history() {
    let mut out = Vec::new();
    for n in 0..40 {
        out.extend_from_slice(format!("line {n} is long enough to wrap\r\n").as_bytes());
    }
    let mut t = term(10, 5, &out);
    let sizes = [(10, 2), (4, 2), (30, 9), (3, 1), (40, 20), (2, 1), (10, 5)];
    for back in [1, 7, 99] {
        t.scroll(back);
        for (cols, rows) in sizes {
            t.resize(Size::new(cols, rows));
            let (offset, history) = t.scroll_position();
            assert!(offset <= history, "{offset} > {history} at {cols}x{rows}");
            for row in 0..rows {
                assert!(t.view_row(row).len() <= usize::from(cols));
            }
        }
    }
}

#[test]
fn alt_screen_resize_does_not_reflow() {
    let mut t = term(5, 3, b"\x1b[?1049habcdefg");
    t.resize(Size::new(10, 3));
    assert_eq!(rows(&t), ["abcde", "fg", ""]);
    t.resize(Size::new(3, 3));
    assert_eq!(rows(&t), ["abc", "fg", ""]);
    assert_eq!(t.scroll_position(), (0, 0));
}

#[test]
fn the_primary_screen_reflows_behind_the_alternate_one() {
    let mut t = term(5, 3, b"abcdefg\x1b[?1049h");
    t.resize(Size::new(10, 3));
    t.feed(b"\x1b[?1049l");
    assert_eq!(rows(&t), ["abcdefg", "", ""]);
}

#[test]
fn fewer_rows_push_the_top_into_history_and_more_pull_it_back() {
    let mut t = term(10, 4, b"r1\r\nr2\r\nr3\r\nr4");
    t.resize(Size::new(10, 2));
    assert_eq!(rows(&t), ["r3", "r4"]);
    assert_eq!(t.scroll_position(), (0, 2));
    t.resize(Size::new(10, 4));
    assert_eq!(rows(&t), ["r1", "r2", "r3", "r4"]);
    assert_eq!(at(&t), (3, 2));
}

#[test]
fn one_column_turns_wide_characters_into_question_marks() {
    let mut t = term(10, 3, "\r\n\r\na中b".as_bytes());
    t.resize(Size::new(1, 3));
    assert_eq!(rows(&t), ["a", "?", "b"]);
    t.resize(Size::new(10, 3));
    assert!(rows(&t).contains(&"a?b".to_owned()), "{:?}", rows(&t));
}

#[test]
fn one_column_puts_a_cursor_on_a_spacer_on_the_question_mark() {
    let mut t = term(10, 3, "\r\n\r\na中b\x1b[3;3H".as_bytes());
    t.resize(Size::new(1, 3));
    assert_eq!(rows(&t), ["a", "?", "b"]);
    let (row, col) = at(&t);
    assert_eq!(cell(&t, row, col).ch, '?');
}

#[test]
fn one_by_one_and_back() {
    let mut t = term(4, 2, "x\r\n中".as_bytes());
    t.resize(Size::new(1, 1));
    assert_eq!(rows(&t), ["?"]);
    t.resize(Size::new(4, 2));
    assert_eq!(rows(&t), ["x", "?"]);
}

#[test]
fn one_column_with_wide_characters_in_history() {
    let mut out = Vec::new();
    for _ in 0..20 {
        out.extend_from_slice("中文 wide\r\n".as_bytes());
    }
    let mut t = term(10, 3, &out);
    t.resize(Size::new(1, 3));
    t.scroll(99);
    let (offset, history) = t.scroll_position();
    assert!(offset <= history && history > 0);
    assert!(
        (0..3).all(|row| t.view_row(row).len() <= 1),
        "no view row is wider than one column"
    );
}

#[test]
fn x17_cutting_rows_ends_the_line_that_wrapped_onto_them() {
    let mut t = term(10, 3, b"x\r\naaaaaaaaaabbb\x1b[2;1H");
    for (cols, rows) in [(10, 2), (20, 2), (10, 2), (10, 3)] {
        t.resize(Size::new(cols, rows));
    }
    t.feed(b"\x1b[3;1Hzz");
    t.resize(Size::new(20, 3));
    assert_eq!(rows(&t), ["x", "aaaaaaaaaa", "zz"]);
}

#[test]
fn x17_a_row_pushed_off_by_il_ends_the_line_that_wrapped_onto_it() {
    let mut t = term(10, 3, b"x\r\naaaaaaaaaabbb\x1b[1;1H\x1b[L");
    t.resize(Size::new(20, 3));
    t.resize(Size::new(10, 3));
    t.feed(b"\x1b[3;1H\nzz");
    t.resize(Size::new(20, 3));
    assert_eq!(rows(&t), ["x", "aaaaaaaaaa", "zz"]);
}

/// Feeds `colour` at 20 columns, widens to 24, feeds `clear`, and asserts
/// no cell keeps a background (X18).
fn x18_cleared_after_widening(colour: &[u8], clear: &[u8]) {
    let mut t = term(20, 3, colour);
    t.resize(Size::new(24, 3));
    t.feed(clear);
    no_background(&t);
}

#[test]
fn x18_a_reset_after_widening_clears_every_cell() {
    x18_cleared_after_widening(b"\x1b[44m\x1b[2J\x1b[0m", b"\x1bc");
}

#[test]
fn x18_entering_the_alternate_screen_after_widening_clears_every_cell() {
    x18_cleared_after_widening(b"\x1b[41m\x1b[?1049h\x1b[?1049l\x1b[0m", b"\x1b[?1049h");
}

#[test]
fn x9_a_wide_char_cut_by_narrowing_the_alternate_screen_leaves_no_orphan() {
    let mut t = term(20, 3, "\x1b[?1049habc中".as_bytes());
    t.resize(Size::new(4, 3));
    t.feed(b"x");
    assert_eq!(rows(&t)[0], "abcx");
    assert_eq!(cell(&t, 0, 2).ch, 'c');
}

/// Asserts that `abcde`, wrapped at 4 columns and then lowered a row by
/// `lower` from row 2, keeps its rows apart when widened (X17).
fn x17_lowered_under_a_wrap(lower: &[u8]) {
    let mut t = term(4, 4, &[b"abcde".as_slice(), lower].concat());
    assert_eq!(rows(&t), ["abcd", "", "e", ""], "{lower:?}");
    t.resize(Size::new(8, 4));
    assert_eq!(rows(&t), ["abcd", "", "e", ""], "{lower:?}");
}

#[test]
fn x17_sd_and_il_end_the_line_above_the_rows_they_lower() {
    x17_lowered_under_a_wrap(b"\x1b[2;4r\x1b[T");
    x17_lowered_under_a_wrap(b"\x1b[2;1H\x1b[L");
}

#[test]
fn x17_sd_at_the_top_ends_the_newest_line_of_history() {
    let mut t = term(4, 2, b"abcdefgh\r\nij\x1b[T");
    assert_eq!(rows(&t), ["", "efgh"]);
    t.resize(Size::new(8, 2));
    t.scroll(1);
    assert_eq!(rows(&t), ["abcd", ""]);
}

/// Shrinks `t` by its top row, then restores the saved cursor and types
/// where it lands: on the line it was saved on, whose row moved up.
fn x24_restored_after_losing_a_row(t: &mut Terminal) {
    t.resize(Size::new(10, 3));
    assert_eq!(rows(t), ["r1", "r2", "r3"]);
    t.feed(b"\x1b8x");
    assert_eq!(rows(t), ["r1", "r2x", "r3"]);
}

/// X24: alacritty only clamps the saved cursor when rows shrink, so after
/// the top rows go into history it restores onto different text.
#[test]
fn x24_the_saved_cursor_moves_up_with_its_row() {
    let mut t = term(10, 4, b"r0\r\nr1\r\nr2\x1b7\r\nr3");
    x24_restored_after_losing_a_row(&mut t);
    assert_eq!(at(&t), (1, 3));
    let mut t = term(10, 4, b"r0\r\nr1\r\nr2\x1b7\r\nr3");
    t.resize(Size::new(10, 3));
    t.resize(Size::new(10, 4));
    t.feed(b"\x1b8x");
    assert_eq!(rows(&t), ["r0", "r1", "r2x", "r3"]);
}

/// X24: a saved cursor whose row went into history goes to the top row,
/// keeping its column.
#[test]
fn x24_a_saved_cursor_whose_row_is_lifted_goes_to_the_top_row() {
    let mut t = term(10, 4, b"r0\x1b7\r\nr1\r\nr2\r\nr3");
    t.resize(Size::new(10, 2));
    t.feed(b"\x1b8x");
    assert_eq!(rows(&t), ["r2x", "r3"]);
}

/// X24: the primary screen's saved cursor follows its rows while the
/// alternate screen is on show, shrinking and growing.
#[test]
fn x24_the_primary_saved_cursor_moves_with_its_row_behind_the_alternate_screen() {
    let mut t = term(10, 4, b"r0\r\nr1\r\nr2\x1b7\r\nr3\x1b[?47h");
    t.resize(Size::new(10, 3));
    t.feed(b"\x1b[?47l\x1b8x");
    assert_eq!(rows(&t), ["r1", "r2x", "r3"]);
    let mut t = term(
        10,
        3,
        b"r0\r\nr1\r\nr2\r\nr3\x1b[2;3H\x1b7\x1b[3;3H\x1b[?47h",
    );
    t.resize(Size::new(10, 4));
    t.feed(b"\x1b[?47l\x1b8x");
    assert_eq!(rows(&t), ["r0", "r1", "r2x", "r3"]);
}

/// X24: the alternate screen's top rows are dropped when it shrinks, and
/// its saved cursor moves up with the rest.
#[test]
fn x24_the_alternate_screen_saved_cursor_moves_up_with_its_row() {
    let mut t = term(10, 4, b"\x1b[?1049hr0\r\nr1\r\nr2\x1b7\r\nr3");
    x24_restored_after_losing_a_row(&mut t);
}

#[test]
fn a_saved_cursor_moves_down_with_rows_pulled_back_from_history() {
    let mut t = term(10, 3, b"r0\r\nr1\r\nr2\r\nr3\x1b[2;3H\x1b7\x1b[3;3H");
    assert_eq!(rows(&t), ["r1", "r2", "r3"]);
    t.resize(Size::new(10, 4));
    t.feed(b"\x1b8x");
    assert_eq!(rows(&t), ["r0", "r1", "r2x", "r3"]);
}

#[test]
fn narrowing_with_little_history_keeps_the_newest_rows() {
    for history in [0, 2] {
        let mut t = Terminal::new(Size::new(6, 3), Config { history });
        t.feed(b"abcdef\r\nghijkl\r\nmnopqr\r\nstuvwx\r\nyz0123");
        t.resize(Size::new(2, 3));
        assert_eq!(rows(&t), ["yz", "01", "23"]);
        assert_eq!(at(&t), (2, 1));
        assert_eq!(t.scroll_position(), (0, history));
        t.scroll(5);
        let expected: &[&str] = if history == 0 {
            &["yz", "01", "23"]
        } else {
            &["uv", "wx", "yz"]
        };
        assert_eq!(rows(&t), expected);
    }
}

#[test]
fn narrowing_with_an_unbounded_history_limit_keeps_every_row() {
    let mut t = Terminal::new(
        Size::new(6, 3),
        Config {
            history: usize::MAX,
        },
    );
    t.feed(b"abcdef\r\nghijkl\r\nmnopqr\r\nstuvwx\r\nyz0123");
    t.resize(Size::new(2, 3));
    assert_eq!(rows(&t), ["yz", "01", "23"]);
    assert_eq!(t.scroll_position(), (0, 12));
    t.scroll(100);
    assert_eq!(rows(&t), ["ab", "cd", "ef"]);
}
