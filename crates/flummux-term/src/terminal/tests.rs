use super::CursorState;
use crate::testing::{CONFIG, at, cell, term, text};
use crate::{Size, Terminal, char_width};

#[test]
fn plain_text_lands_on_the_first_row() {
    let t = term(10, 3, b"hello");
    assert_eq!(text(&t, 0), "hello");
    assert_eq!(at(&t), (0, 5));
}

#[test]
fn text_wraps_at_the_last_column() {
    let t = term(5, 3, b"abcdefg");
    assert_eq!(text(&t, 0), "abcde");
    assert_eq!(text(&t, 1), "fg");
}

#[test]
fn crlf_moves_to_the_next_line() {
    let t = term(10, 3, b"a\r\nb");
    assert_eq!(text(&t, 0), "a");
    assert_eq!(text(&t, 1), "b");
}

#[test]
fn a_line_feed_at_the_bottom_scrolls() {
    let t = term(3, 2, b"1\r\n2\r\n3");
    assert_eq!(text(&t, 0), "2");
    assert_eq!(text(&t, 1), "3");
}

#[test]
fn a_line_feed_keeps_a_pending_wrap() {
    let t = term(5, 3, b"abcde\nx");
    assert_eq!(text(&t, 1), "");
    assert_eq!(text(&t, 2), "x");
}

#[test]
fn backspace_steps_back_and_cancels_a_pending_wrap() {
    let t = term(3, 2, b"abc\x08z");
    assert_eq!(text(&t, 0), "azc");
    assert_eq!(at(&t), (0, 2));
}

#[test]
fn a_tab_moves_to_the_next_stop_and_marks_the_blank_it_leaves() {
    let t = term(20, 2, b"a\tb");
    assert_eq!(cell(&t, 0, 1).ch, '\t');
    assert_eq!(cell(&t, 0, 8).ch, 'b');
    assert_eq!(at(&t), (0, 9));
}

#[test]
fn a_tab_stops_at_the_last_column() {
    let t = term(10, 2, b"\t\t\t");
    assert_eq!(at(&t), (0, 9));
}

#[test]
fn invalid_utf8_prints_replacement() {
    let t = term(10, 2, b"a\xffb");
    assert_eq!(text(&t, 0), "a\u{FFFD}b");
}

#[test]
fn utf8_split_across_feeds_prints_once() {
    let bytes = "é".as_bytes();
    let mut t = term(10, 2, &bytes[..1]);
    t.feed(&bytes[1..]);
    assert_eq!(text(&t, 0), "é");
    assert_eq!(at(&t), (0, 1));
}

#[test]
fn zero_sizes_are_clamped() {
    let t = Terminal::new(Size::new(0, 0), CONFIG);
    assert_eq!(t.size(), Size { cols: 1, rows: 1 });
}

#[test]
fn char_width_basics() {
    assert_eq!(char_width('a'), 1);
    assert_eq!(char_width('中'), 2);
    assert_eq!(char_width('\u{301}'), 0);
    assert_eq!(char_width('\u{7}'), 0);
}

#[test]
fn resize_truncates_and_pads() {
    let mut t = term(5, 3, b"abcde\r\nfghij\r\nklm");
    t.resize(Size::new(3, 4));
    assert_eq!(text(&t, 0), "abc");
    assert_eq!(text(&t, 2), "klm");
    assert_eq!(t.view_row(3).len(), 3);
    assert_eq!(at(&t), (2, 2));
}

#[test]
fn resize_blanks_a_wide_char_cut_in_half() {
    let mut t = term(4, 2, "a中".as_bytes());
    t.resize(Size::new(2, 2));
    assert_eq!(cell(&t, 0, 1), &flummux_protocol::Cell::default());
}

#[test]
fn a_row_past_the_bottom_is_empty() {
    let t = term(4, 2, b"");
    assert_eq!(t.view_row(2).len(), 0);
}

#[test]
fn printing_past_the_end_marks_the_row_wrapped() {
    let t = term(5, 3, b"abcdefg");
    assert!(t.emu.grid.row(0).is_some_and(|r| r.wrapped));
    assert!(t.emu.grid.row(1).is_some_and(|r| !r.wrapped));
}

#[test]
fn printing_into_the_last_column_clears_wrapped() {
    let mut t = term(5, 3, b"abcdefg");
    t.emu.cursor = CursorState {
        row: 0,
        col: 4,
        pending_wrap: false,
    };
    t.feed(b"x");
    assert!(t.emu.grid.row(0).is_some_and(|r| !r.wrapped));
}

#[test]
fn huge_counts_do_bounded_work() {
    let mut inputs: Vec<Vec<u8>> = b"@PXLMSTIZABCD"
        .iter()
        .map(|&f| [b"\x1b[65535".as_slice(), &[f]].concat())
        .collect();
    inputs.push(b"a\x1b[65535b".to_vec());
    for bytes in inputs {
        let t = term(80, 24, &bytes);
        assert!(
            t.emu.cells_written <= 80 * 24 + 1,
            "{:?} wrote {} cells",
            String::from_utf8_lossy(&bytes),
            t.emu.cells_written
        );
    }
}

/// In insert mode each row's cells move once and the copies are then
/// written, so REP costs two screens of writes, plus a row for the first
/// character's own insert.
#[test]
fn huge_rep_counts_in_insert_mode_do_bounded_work() {
    let inputs: [&[u8]; 2] = [b"\x1b[4ha\x1b[65535b", "\x1b[4h中\x1b[65535b".as_bytes()];
    for bytes in inputs {
        let t = term(80, 24, bytes);
        assert!(
            t.emu.cells_written <= 2 * 80 * 24 + 80 + 2,
            "{:?} wrote {} cells",
            String::from_utf8_lossy(bytes),
            t.emu.cells_written
        );
    }
}

#[test]
fn resize_keeps_custom_tab_stops_and_adds_defaults() {
    let mut t = term(10, 2, b"\x1b[3g\x1b[4G\x1bH");
    t.resize(Size::new(20, 2));
    t.feed(b"\r\ta\tb");
    assert_eq!(cell(&t, 0, 3).ch, 'a');
    assert_eq!(cell(&t, 0, 16).ch, 'b');
}
