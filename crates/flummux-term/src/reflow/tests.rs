use crate::Size;
use crate::testing::{at, rows, term};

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
    assert_eq!(at(&t), (2, 4));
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
                assert_eq!(t.view_row(row).len(), usize::from(cols));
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
