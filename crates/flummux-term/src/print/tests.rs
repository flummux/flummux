use flummux_protocol::{Cell, CellWidth, MAX_ZEROWIDTH};

use crate::testing::{at, cell, term, text};
use crate::{Config, Size, Terminal};

#[test]
fn wide_char_takes_two_cells() {
    let t = term(10, 2, "中".as_bytes());
    assert_eq!(cell(&t, 0, 0).ch, '中');
    assert_eq!(cell(&t, 0, 0).width, CellWidth::Wide);
    assert_eq!(cell(&t, 0, 1).width, CellWidth::WideSpacer);
    assert_eq!(at(&t), (0, 2));
}

#[test]
fn wide_char_at_the_last_column_wraps_and_pads() {
    let t = term(3, 2, "ab中".as_bytes());
    assert_eq!(cell(&t, 0, 2), &Cell::default());
    assert_eq!(cell(&t, 1, 0).width, CellWidth::Wide);
    assert_eq!(cell(&t, 1, 1).width, CellWidth::WideSpacer);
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
    assert_eq!(cell(&t, 0, 0).width, CellWidth::Normal);
    assert_eq!(text(&t, 1), "é");
}

#[test]
fn combining_mark_joins_the_previous_cell() {
    let t = term(10, 2, "e\u{301}".as_bytes());
    assert_eq!(cell(&t, 0, 0).zerowidth, ['\u{301}']);
    assert_eq!(at(&t), (0, 1));
}

#[test]
fn marks_beyond_the_cap_are_dropped() {
    let config = Config { history: 0 };
    let mut t = Terminal::new(Size::new(10, 2), config);
    t.feed(format!("e{}", "\u{301}".repeat(100)).as_bytes());
    assert_eq!(cell(&t, 0, 0).zerowidth.len(), MAX_ZEROWIDTH);
}

#[test]
fn a_mark_after_a_wide_char_joins_the_wide_cell() {
    let t = term(10, 2, "中\u{301}".as_bytes());
    assert_eq!(cell(&t, 0, 0).zerowidth, ['\u{301}']);
    assert_eq!(cell(&t, 0, 1).zerowidth.len(), 0);
}

#[test]
fn a_mark_at_column_zero_with_nothing_before_is_kept_on_column_zero() {
    let t = term(10, 2, "\u{301}".as_bytes());
    assert_eq!(cell(&t, 0, 0).ch, ' ');
    assert_eq!(cell(&t, 0, 0).zerowidth, ['\u{301}']);
    assert_eq!(at(&t), (0, 0));
}

#[test]
fn a_mark_with_a_wrap_pending_joins_the_last_cell() {
    let t = term(5, 2, "abcde\u{301}".as_bytes());
    assert_eq!(cell(&t, 0, 4).zerowidth, ['\u{301}']);
    assert_eq!(text(&t, 1), "");
}

#[test]
fn printing_over_a_cell_drops_its_marks() {
    let t = term(10, 2, "e\u{301}\rx".as_bytes());
    assert_eq!(cell(&t, 0, 0).ch, 'x');
    assert_eq!(cell(&t, 0, 0).zerowidth.len(), 0);
}

#[test]
fn overwriting_the_spacer_blanks_the_wide_half() {
    let t = term(10, 2, "中\u{301}\x08x".as_bytes());
    assert_eq!(cell(&t, 0, 0), &Cell::default());
    assert_eq!(cell(&t, 0, 1).ch, 'x');
    assert_eq!(cell(&t, 0, 1).width, CellWidth::Normal);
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

/// X10: alacritty rotates the spacer of the row-end wide char under the
/// cursor, and overwriting it blanks the char left of the cursor.
#[test]
fn x10_insert_mode_drops_a_wide_char_pushed_off_the_row() {
    let t = term(4, 2, "xa中\x1b[3G\x1b[4hb".as_bytes());
    assert_eq!(text(&t, 0), "xab");
    assert_eq!(cell(&t, 0, 3), &Cell::default());
    assert_eq!(at(&t), (0, 3));
}

#[test]
fn insert_mode_shifts_the_rest_of_the_row() {
    let t = term(10, 2, "ab中cd\x1b[2G\x1b[4hxy".as_bytes());
    assert_eq!(text(&t, 0), "axyb中 cd");
    assert_eq!(cell(&t, 0, 4).width, CellWidth::Wide);
}

#[test]
fn rep_in_insert_mode_shifts_the_row() {
    let t = term(6, 2, b"abc\x1b[1G\x1b[4hx\x1b[2b");
    assert_eq!(text(&t, 0), "xxxabc");
    assert_eq!(at(&t), (0, 3));
}

/// Each case's REP prints every copy it asks for, so it must leave the
/// screen exactly as printing the copies one by one does.
#[test]
fn rep_in_insert_mode_matches_printing_the_copies() {
    let cases: [(u16, u16, &str, &str, usize); 5] = [
        (4, 2, "abcd\x1b[2;1Hefgh\x1b[1;3H\x1b[4h", "x", 3),
        (
            10,
            3,
            "abcdefghij\x1b[2;1Hklmnopqrst\x1b[1;4H\x1b[4h",
            "y",
            12,
        ),
        (10, 2, "ab中文字体\x1b[1;2H\x1b[4h", "z", 6),
        (5, 2, "ab中\x1b[2;1H中中\x1b[1;2H\x1b[4h", "中", 3),
        (7, 2, "a中b中\x1b[1;3H\x1b[4h", "中", 2),
    ];
    for case in cases {
        assert_rep_prints_the_copies(case);
    }
}

/// Asserts that, after `setup` on a `cols` x `rows` screen, `ch` and a REP
/// of `copies` leave the screen as printing `copies + 1` of `ch` does.
fn assert_rep_prints_the_copies((cols, rows, setup, ch, copies): (u16, u16, &str, &str, usize)) {
    let rep = term(cols, rows, format!("{setup}{ch}\x1b[{copies}b").as_bytes());
    let one_by_one = term(
        cols,
        rows,
        format!("{setup}{}", ch.repeat(copies + 1)).as_bytes(),
    );
    for row in 0..rows {
        assert_eq!(
            rep.view_row(row),
            one_by_one.view_row(row),
            "{setup:?} row {row}"
        );
    }
    assert_eq!(at(&rep), at(&one_by_one), "{setup:?}");
}

#[test]
fn rep_with_a_pending_wrap_above_the_last_row_wraps() {
    let cases: [(u16, u16, &str, &str, usize); 5] = [
        (3, 2, "ab", "c", 1),
        (3, 3, "ab", "c", 6),
        (4, 2, "ab", "中", 2),
        (3, 2, "\x1b[2;1Hxyz\x1b[1;1H\x1b[4hab", "c", 1),
        (3, 2, "\x1b[?7lab", "c", 4),
    ];
    for case in cases {
        assert_rep_prints_the_copies(case);
    }
}

#[test]
fn rep_repeats_the_last_char() {
    let t = term(10, 2, b"a\x1b[3b");
    assert_eq!(text(&t, 0), "aaaa");
}

#[test]
fn rep_is_capped_at_the_cells_left() {
    let t = term(4, 2, b"\x1b[2;3Ha\x1b[9b");
    assert_eq!(text(&t, 0), "");
    assert_eq!(text(&t, 1), "  aa");
}

#[test]
fn rep_of_a_wide_char_is_capped_by_width() {
    let t = term(6, 1, "中\x1b[9b".as_bytes());
    assert_eq!(text(&t, 0), "中 中 中");
    assert_eq!(cell(&t, 0, 4).width, CellWidth::Wide);
}

#[test]
fn rep_with_a_pending_wrap_does_nothing() {
    let t = term(3, 1, b"abc\x1b[5b");
    assert_eq!(text(&t, 0), "abc");
}

#[test]
fn rep_of_a_wide_char_stops_before_it_would_scroll() {
    let t = term(5, 2, "\x1b[3G中\x1b[9b".as_bytes());
    assert_eq!(cell(&t, 0, 2).ch, '中');
    assert_eq!(cell(&t, 1, 0).ch, '中');
    assert_eq!(cell(&t, 1, 2).ch, '中');
    assert_eq!(cell(&t, 1, 4), &Cell::default());
}

#[test]
fn rep_remembers_the_char_across_other_sequences() {
    let t = term(10, 2, b"a\x1b[2C\x1b[2;1H\x1b[K\x1b[b");
    assert_eq!(text(&t, 1), "a");
}

#[test]
fn rep_of_a_mark_is_capped_by_the_mark_limit() {
    let t = term(10, 2, "e\u{301}\x1b[99b".as_bytes());
    assert_eq!(cell(&t, 0, 0).zerowidth.len(), MAX_ZEROWIDTH);
}

#[test]
fn rep_with_nothing_printed_does_nothing() {
    let t = term(10, 2, b"\x1b[3b");
    assert_eq!(text(&t, 0), "");
    assert_eq!(at(&t), (0, 0));
}
