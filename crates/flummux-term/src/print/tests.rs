use crate::testing::{at, cell, term, text};
use crate::{Cell, Config, Size, Terminal, Width};

#[test]
fn wide_char_takes_two_cells() {
    let t = term(10, 2, "中".as_bytes());
    assert_eq!(cell(&t, 0, 0).ch, '中');
    assert_eq!(cell(&t, 0, 0).width, Width::Wide);
    assert_eq!(cell(&t, 0, 1).width, Width::WideSpacer);
    assert_eq!(at(&t), (0, 2));
}

#[test]
fn wide_char_at_the_last_column_wraps_and_pads() {
    let t = term(3, 2, "ab中".as_bytes());
    assert_eq!(cell(&t, 0, 2), &Cell::default());
    assert_eq!(cell(&t, 1, 0).width, Width::Wide);
    assert_eq!(cell(&t, 1, 1).width, Width::WideSpacer);
    assert_eq!(at(&t), (1, 2));
}

#[test]
fn a_wide_char_ending_on_the_last_column_leaves_a_wrap_pending() {
    let t = term(4, 2, "ab中x".as_bytes());
    assert_eq!(text(&t, 0), "ab中");
    assert_eq!(text(&t, 1), "x");
}

#[test]
fn a_wide_char_in_one_column_is_a_question_mark() {
    let t = term(1, 2, "中é".as_bytes());
    assert_eq!(cell(&t, 0, 0).ch, '?');
    assert_eq!(cell(&t, 0, 0).width, Width::Normal);
    assert_eq!(text(&t, 1), "é");
}

#[test]
fn combining_mark_joins_the_previous_cell() {
    let t = term(10, 2, "e\u{301}".as_bytes());
    assert_eq!(cell(&t, 0, 0).marks(), ['\u{301}']);
    assert_eq!(at(&t), (0, 1));
}

#[test]
fn marks_beyond_the_cap_are_dropped() {
    let config = Config {
        history: 0,
        max_marks: 16,
    };
    let mut t = Terminal::new(Size::new(10, 2), config);
    t.feed(format!("e{}", "\u{301}".repeat(100)).as_bytes());
    assert_eq!(cell(&t, 0, 0).marks().len(), 16);
}

#[test]
fn a_mark_after_a_wide_char_joins_the_wide_cell() {
    let t = term(10, 2, "中\u{301}".as_bytes());
    assert_eq!(cell(&t, 0, 0).marks(), ['\u{301}']);
    assert_eq!(cell(&t, 0, 1).marks().len(), 0);
}

#[test]
fn a_mark_at_column_zero_with_nothing_before_is_kept_on_column_zero() {
    let t = term(10, 2, "\u{301}".as_bytes());
    assert_eq!(cell(&t, 0, 0).ch, ' ');
    assert_eq!(cell(&t, 0, 0).marks(), ['\u{301}']);
    assert_eq!(at(&t), (0, 0));
}

#[test]
fn a_mark_with_a_wrap_pending_joins_the_last_cell() {
    let t = term(5, 2, "abcde\u{301}".as_bytes());
    assert_eq!(cell(&t, 0, 4).marks(), ['\u{301}']);
    assert_eq!(text(&t, 1), "");
}

#[test]
fn printing_over_a_cell_drops_its_marks() {
    let t = term(10, 2, "e\u{301}\rx".as_bytes());
    assert_eq!(cell(&t, 0, 0).ch, 'x');
    assert_eq!(cell(&t, 0, 0).marks().len(), 0);
}

#[test]
fn overwriting_the_spacer_blanks_the_wide_half() {
    let t = term(10, 2, "中\u{301}\x08x".as_bytes());
    assert_eq!(cell(&t, 0, 0), &Cell::default());
    assert_eq!(cell(&t, 0, 1).ch, 'x');
    assert_eq!(cell(&t, 0, 1).width, Width::Normal);
}

#[test]
fn overwriting_the_wide_half_frees_the_spacer() {
    let t = term(10, 2, "中\rx".as_bytes());
    assert_eq!(cell(&t, 0, 0).ch, 'x');
    assert_eq!(cell(&t, 0, 1), &Cell::default());
}

#[test]
fn a_control_char_that_reaches_print_is_dropped() {
    let t = term(10, 2, b"a\x7fb");
    assert_eq!(text(&t, 0), "ab");
}
