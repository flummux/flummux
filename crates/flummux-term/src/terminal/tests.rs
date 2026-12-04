use flummux_protocol::{Cell, Color};

use super::CursorState;
use crate::cell::Pen;
use crate::grid::Row;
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
fn x21_cbt_with_no_stop_to_the_left_goes_to_the_first_column() {
    let t = term(10, 2, b"\x1b[3g\x1b[1;6H\x1b[Zx");
    assert_eq!(text(&t, 0), "x");
    let t = term(10, 2, b"\x1b[1;3H\x1b[0g\x1b[1;6H\x1b[Zx");
    assert_eq!(text(&t, 0), "x");
}

#[test]
fn cbt_stops_at_the_stop_to_the_left() {
    let t = term(20, 2, b"\x1b[1;13H\x1b[Zx");
    assert_eq!(text(&t, 0), "        x");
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

/// X19: vte, and alacritty with it, drops the `x` when the read that
/// completes a split character also cuts the next one.
#[test]
fn a_character_after_a_completed_split_one_is_kept() {
    let mut t = term(10, 2, b"\xe4\xb8");
    t.feed(b"\xad\xcc");
    t.feed(b"\x81x\xe4\xb8\xad\xcc\x82\xcc\x83");
    assert_eq!(text(&t, 0), "中 x中");
}

#[test]
fn an_unterminated_osc_then_text_still_prints() {
    let mut t = term(10, 2, b"\x1b]0;");
    t.feed(&vec![b'a'; 10 << 20]);
    t.feed(b"\x07hi");
    assert!(text(&t, 0).starts_with("hi"), "{:?}", text(&t, 0));
}

#[test]
fn a_lead_byte_then_ascii_in_the_next_feed_prints_a_replacement() {
    let mut t = term(10, 2, b"a\xe4");
    t.feed(b"b");
    assert_eq!(text(&t, 0), "a\u{FFFD}b");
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
fn resize_pads_with_blank_cells() {
    let mut t = term(3, 2, b"abc");
    t.resize(Size::new(5, 4));
    assert_eq!(text(&t, 0), "abc");
    assert_eq!(t.view_row(3).len(), 5);
    assert_eq!(at(&t), (0, 3));
}

#[test]
fn resize_blanks_a_wide_char_cut_in_half() {
    let mut t = term(4, 2, "\x1b[?1049ha中".as_bytes());
    t.resize(Size::new(2, 2));
    assert_eq!(cell(&t, 0, 1), &Cell::default());
}

#[test]
fn a_row_past_the_bottom_is_empty() {
    let t = term(4, 2, b"");
    assert_eq!(t.view_row(2).len(), 0);
}

#[test]
fn printing_past_the_end_marks_the_row_wrapped() {
    let t = term(5, 3, b"abcdefg");
    assert!(t.emu.grid.row(0).is_some_and(Row::wraps));
    assert!(t.emu.grid.row(1).is_some_and(|r| !r.wraps()));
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
    assert!(t.emu.grid.row(0).is_some_and(|r| !r.wraps()));
}

/// Counts write cells, so only the sequences that write cells (`@ P X L M S
/// T` and REP) are tested by it. The motion and tab sequences (`A B C D I Z`)
/// write none and pass trivially; the golden corpus checks where their
/// counts leave the cursor.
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

#[test]
fn scrolling_fills_with_the_pen_background() {
    let mut t = term(4, 3, b"a");
    t.emu.pen.bg = Color::Indexed(4);
    t.feed(b"\x1b[S\x1b[T");
    assert_eq!(cell(&t, 0, 0).bg, Color::Indexed(4));
    assert_eq!(cell(&t, 2, 3).bg, Color::Default);
}

#[test]
fn save_and_restore_keep_the_position_pen_sets_and_pending_wrap() {
    let mut t = term(5, 3, b"abcde\x1b(0");
    t.emu.pen.fg = Color::Indexed(2);
    t.feed(b"\x1b7");
    t.emu.pen.fg = Color::Default;
    t.feed(b"\x1b(B\x1b[3;3H\x1b8q");
    assert_eq!(at(&t), (1, 1));
    assert_eq!(cell(&t, 1, 0).ch, '─');
    assert_eq!(cell(&t, 1, 0).fg, Color::Indexed(2));
}

#[test]
fn restore_with_nothing_saved_homes_the_cursor_and_clears_the_pen() {
    let mut t = term(5, 3, b"\x1b[3;3H");
    t.emu.pen.fg = Color::Indexed(2);
    t.feed(b"\x1b8x");
    assert_eq!(at(&t), (0, 1));
    assert_eq!(cell(&t, 0, 0).fg, Color::Default);
}

/// X12: alacritty saves neither the shift nor origin mode.
#[test]
fn x12_save_keeps_the_shift_and_origin_mode() {
    let t = term(10, 5, b"\x1b)0\x1b[2;4r\x1b7\x0e\x1b[?6h\x1b8\x1b[1;1HqA");
    assert_eq!(text(&t, 0), "qA");
    let t = term(
        10,
        5,
        b"\x1b)0\x1b[2;4r\x1b[?6h\x0e\x1b7\x0f\x1b[?6l\x1b8qA\x1b[1;1HX",
    );
    assert_eq!(text(&t, 1), "XA");
    let t = term(10, 5, b"\x1b[2;4r\x1b[?6l\x1b7\x1b[?6h\x1b8\x1b[1;1Hx");
    assert_eq!(text(&t, 0), "x");
}

#[test]
fn reset_restores_every_default() {
    let mut t = term(
        10,
        5,
        b"\x1b[2;4r\x1b[?6h\x1b[?7l\x1b[4h\x1b[3g\x1b[3;3H\x1b7\x1b(0\x1b)0\x0eq",
    );
    t.emu.pen.fg = Color::Indexed(2);
    t.feed(b"\x1bc");
    assert_eq!(at(&t), (0, 0));
    assert_eq!(t.emu.pen, Pen::default());
    t.feed(b"abcdefghijklmn\x1b[1;1H\ta");
    assert_eq!(text(&t, 0), "abcdefghaj");
    assert_eq!(text(&t, 1), "klmn");
    t.feed(b"\x1b[5;1H\n\x1b8q");
    assert_eq!(text(&t, 0), "qlmn");
}

#[test]
fn reset_clears_the_screen_and_a_pending_wrap() {
    let t = term(5, 3, b"abcde\x1bcx");
    assert_eq!(text(&t, 0), "x");
    assert_eq!(text(&t, 1), "");
}

#[test]
fn reset_keeps_the_character_rep_repeats() {
    let t = term(10, 2, b"a\x1bc\x1b[3b");
    assert_eq!(text(&t, 0), "aaa");
}

#[test]
fn history_keeps_each_row_as_it_was() {
    let mut t = Terminal::new(Size::new(4, 2), CONFIG);
    t.feed("abcde\u{301}\r\n\r\n\r\n".as_bytes());
    let oldest = &t.emu.history.rows[0];
    assert!(oldest.wraps());
    assert_eq!(oldest.cells[3].ch, 'd');
    assert!(!t.emu.history.rows[1].wraps());
    assert_eq!(t.emu.history.rows[1].cells[0].zerowidth, ['\u{301}']);
}

#[test]
fn su_and_sd_with_huge_counts_cost_one_region() {
    for bytes in [&b"\x1b[65535S"[..], b"\x1b[65535T"] {
        let t = term(80, 24, bytes);
        assert_eq!(t.emu.cells_written, 80 * 24, "{bytes:?}");
    }
}

#[test]
fn blank_rows_scrolled_into_history_stay_shared() {
    let t = term(4, 3, b"\x1b[3S\x1b[3S");
    let rows = &t.emu.history.rows;
    assert_eq!(rows.len(), 6);
    assert!(
        rows.iter()
            .skip(3)
            .all(|row| std::sync::Arc::ptr_eq(row, &rows[3]))
    );
}
