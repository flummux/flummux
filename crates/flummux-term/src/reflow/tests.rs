use flummux_protocol::{CellWidth, Color};

use crate::testing::{at, cell, pads, rows, scrolled_back_under_two_full_lines, term};
use crate::{Config, Size, Terminal};

mod blank_rows;
mod cleared;
mod cursor_line;
mod saved;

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
    assert_eq!(rows(&t), ["", "abc", "中 Z"]);
    assert_eq!(at(&t), (2, 3));
    t.feed(b"Q");
    assert_eq!(rows(&t)[2], "中 ZQ");
}

#[test]
fn x20_a_cursor_on_the_wide_character_moves_down_with_it() {
    let mut t = term(10, 3, "\r\nabc中Z\x1b[2;4H".as_bytes());
    t.resize(Size::new(4, 3));
    assert_eq!(at(&t), (2, 0));
    assert_eq!(cell(&t, 2, 0).ch, '中');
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
        b"h1\r\nh2\r\nh3\r\n\r\n\r\n\x1b[Haaaaaaaaaabbbbbbbbbb\x1b[3;1Hzz\x1b[2;4H",
    );
    t.resize(Size::new(15, 3));
    assert_eq!(rows(&t), ["aaaaaaaaaabbbbb", "bbbbb", "zz"]);
    assert_eq!(at(&t), (0, 13));
}

/// X52: alacritty drops the blank row to bring `h3` onto the screen, so that
/// the cursor stays on its row.
#[test]
fn x52_widening_keeps_blank_rows_when_the_cursor_rises_with_its_line() {
    let mut t = term(
        10,
        3,
        b"h1\r\nh2\r\nh3\r\n\r\n\r\n\x1b[Haaaaaaaaaabbbbbbbbbb\x1b[2;4H",
    );
    t.resize(Size::new(15, 3));
    assert_eq!(rows(&t), ["aaaaaaaaaabbbbb", "bbbbb", ""]);
    assert_eq!(at(&t), (0, 13));
}

/// Issue #456: the padding that a wide character leaves on the joined row is
/// no column the cursor moved over.
#[test]
fn widening_keeps_the_cursor_on_its_character_beside_new_padding() {
    for (goto, printed) in [("2;1", ["abcX", "中"]), ("2;2", ["abcd", "X"])] {
        let mut t = term(3, 3, format!("abcd中\x1b[{goto}H").as_bytes());
        t.resize(Size::new(5, 3));
        assert_eq!(rows(&t), ["abcd", "中", ""]);
        t.feed(b"X");
        assert_eq!(rows(&t)[..2], printed, "{goto}");
    }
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

/// X2: going by way of one column leaves what going straight there leaves.
#[test]
fn x2_a_wide_character_comes_back_from_one_column() {
    for text in [
        "a中b",
        "中",
        "ab中",
        "中文字",
        "a中\u{301}文z",
        "中\r\n文x",
        "\x1b[44m中\x1b[0mb",
    ] {
        for cols in [2, 3, 4, 10] {
            let mut direct = term(20, 6, text.as_bytes());
            direct.resize(Size::new(cols, 6));
            let mut squeezed = term(20, 6, text.as_bytes());
            squeezed.resize(Size::new(1, 6));
            squeezed.resize(Size::new(cols, 6));
            let case = format!("{text:?} at {cols} columns");
            assert_eq!(rows(&squeezed), rows(&direct), "{case}");
            for row in 0..6 {
                assert_eq!(squeezed.view_row(row), direct.view_row(row), "{case}");
            }
            let cursor = |t: &Terminal| t.emulator().cursor;
            assert_eq!(cursor(&squeezed), cursor(&direct), "{case}");
        }
    }
}

#[test]
fn x2_one_column_keeps_a_wide_character_whole_in_its_cell() {
    let mut t = term(10, 3, "\r\n\r\na中b".as_bytes());
    t.resize(Size::new(1, 3));
    assert_eq!(rows(&t), ["a", "中", "b"]);
    assert_eq!(t.view_row(1).len(), 1);
    assert_eq!(cell(&t, 1, 0).width, CellWidth::Wide);
}

#[test]
fn x2_a_cursor_on_either_half_of_a_wide_character_stays_on_it() {
    for half in ["\x1b[3;2H", "\x1b[3;3H"] {
        let mut t = term(10, 3, format!("\r\n\r\na中b{half}").as_bytes());
        for cols in [1, 10] {
            t.resize(Size::new(cols, 3));
            let (row, col) = at(&t);
            assert_eq!(cell(&t, row, col).ch, '中', "{half:?} at {cols} columns");
        }
    }
}

#[test]
fn x2_one_by_one_and_back() {
    let mut t = term(4, 2, "x\r\n中".as_bytes());
    t.resize(Size::new(1, 1));
    assert_eq!(rows(&t), ["中"]);
    t.resize(Size::new(4, 2));
    assert_eq!(rows(&t), ["x", "中"]);
}

#[test]
fn x2_the_alternate_screen_gives_back_the_wide_character_it_kept() {
    let mut t = term(6, 2, "\x1b[?1049h\x1b[H中文\r\na中".as_bytes());
    for cols in [1, 6] {
        t.resize(Size::new(cols, 2));
        assert_eq!(rows(&t), ["中", "a"], "{cols} columns");
    }
    assert_eq!(cell(&t, 0, 1).width, CellWidth::WideSpacer);
}

#[test]
fn x2_a_wide_character_printed_into_one_column_widens_too() {
    let mut t = term(1, 4, "a中\u{301}b".as_bytes());
    assert_eq!(rows(&t), ["a", "中", "b", ""]);
    t.resize(Size::new(10, 4));
    assert_eq!(rows(&t), ["a中 b", "", "", ""]);
    assert_eq!(cell(&t, 0, 1).zerowidth.as_slice(), ['\u{301}']);
    assert_eq!(cell(&t, 0, 2).width, CellWidth::WideSpacer);
    assert_eq!(at(&t), (0, 4));
}

#[test]
fn x2_a_wide_character_replaced_in_one_column_does_not_come_back() {
    for (edit, left) in [
        ("\x1b[Hx", "x"),
        ("\x1b[H\x1b[K", ""),
        ("\x1b[H\x1b[X", ""),
        ("\x1b[H\x1b[P", ""),
        ("\x1b[H\x1b[@", ""),
    ] {
        let mut t = term(1, 2, "中".as_bytes());
        t.feed(edit.as_bytes());
        for cols in [1, 6] {
            t.resize(Size::new(cols, 2));
            assert_eq!(rows(&t), [left, ""], "{edit:?} at {cols} columns");
        }
    }
}

#[test]
fn x2_a_view_scrolled_back_keeps_its_wide_character_on_top() {
    let mut t = term(1, 2, "中\r\n文\r\nc\r\nd\r\ne".as_bytes());
    t.scroll(2);
    for cols in [1, 6] {
        t.resize(Size::new(cols, 2));
        assert_eq!(rows(&t), ["文", "c"], "{cols} columns");
    }
    assert_eq!(cell(&t, 0, 1).width, CellWidth::WideSpacer);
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
    assert_eq!(rows(&t)[0], "abc");
    assert_eq!(cell(&t, 0, 3).width, CellWidth::Normal);
    t.feed(b"x");
    assert_eq!(rows(&t)[..2], ["abc", "x"]);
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

/// X31: alacritty keeps the padding when a row shrink cuts the wrap (X17),
/// so narrowing past it wraps the row again and widening joins the
/// unrelated text typed below. flummux-term takes the padding with the wrap,
/// leaving the blank a printed blank would.
#[test]
fn x31_a_row_shrink_takes_the_padding_with_the_wrap() {
    for (printed, below) in [("abc界", "界"), ("abc xy", "xy")] {
        let mut t = term(4, 2, format!("{printed}\x1b[1;1H").as_bytes());
        assert_eq!(rows(&t), ["abc", below]);
        t.resize(Size::new(4, 1));
        assert!(!pads(&t, 0), "{printed:?}");
        t.resize(Size::new(3, 1));
        assert_eq!(rows(&t), ["abc"], "{printed:?}");
        t.resize(Size::new(3, 2));
        t.feed(b"\x1b[2;1Hzz");
        for cols in [8, 2, 8, 3] {
            t.resize(Size::new(cols, 2));
            let top = if cols == 2 { "c" } else { "abc" };
            assert_eq!(rows(&t), [top, "zz"], "{printed:?} at {cols} columns");
        }
    }
}

/// Feeds `abc界` at 4 x 4, then `cut` and `zz` on row 2, and asserts the
/// row above keeps no padding and stays apart from `zz` while the screen
/// narrows and widens (X31). `abcde`, whose row wrapped onto a narrow
/// character, does the same (X17).
fn x31_cut_under(cut: &str) {
    for (printed, kept) in [("abc界", "abc"), ("abcde", "abcd")] {
        let mut t = term(4, 4, format!("{printed}{cut}\x1b[2;1Hzz").as_bytes());
        assert!(!pads(&t, 0), "{cut:?}");
        let before = rows(&t);
        assert_eq!(before[..2], [kept, "zz"], "{cut:?}");
        for cols in [3, 8, 2, 8] {
            t.resize(Size::new(cols, 4));
        }
        assert_eq!(rows(&t), before, "{printed:?} {cut:?}");
    }
}

/// X31: IL, DL, SU and SD in a region take the padding with the wrap they
/// cut, where alacritty keeps it and narrowing joins the rows again.
#[test]
fn x31_il_dl_su_and_sd_take_the_padding_with_the_wrap() {
    x31_cut_under("\x1b[2;1H\x1b[L");
    x31_cut_under("\x1b[2;1H\x1b[M");
    x31_cut_under("\x1b[2;4r\x1b[S\x1b[r\x1b[3J");
    x31_cut_under("\x1b[2;4r\x1b[T\x1b[r");
}

/// X31: a row lowered onto the bottom row loses the row it wrapped onto, and
/// its padding with it.
#[test]
fn x31_a_row_lowered_to_the_bottom_takes_the_padding_with_the_wrap() {
    for lower in ["\x1b[T", "\x1b[1;1H\x1b[L"] {
        let mut t = term(4, 3, format!("\r\nabc界{lower}").as_bytes());
        assert!(!pads(&t, 2), "{lower:?}");
        t.resize(Size::new(3, 3));
        t.resize(Size::new(3, 4));
        t.feed(b"\x1b[4;1Hzz");
        t.resize(Size::new(8, 4));
        assert_eq!(rows(&t), ["", "", "abc", "zz"], "{lower:?}");
    }
}

/// X31: SD and DL at the top cut the newest line of history (X17), which
/// keeps no padding either, so it stays in history through a narrow and a
/// widen.
#[test]
fn x31_sd_and_dl_at_the_top_take_the_padding_from_history() {
    for (cut, left) in [("\x1b[T", ["", "界"]), ("\x1b[H\x1b[M", ["ij", ""])] {
        let mut t = term(4, 2, format!("abc界\r\nij{cut}").as_bytes());
        assert_eq!(rows(&t), left, "{cut:?}");
        t.resize(Size::new(3, 2));
        t.resize(Size::new(8, 2));
        assert_eq!(rows(&t), left, "{cut:?}");
        assert_eq!(t.scroll_position(), (0, 1), "{cut:?}");
        t.scroll(1);
        assert_eq!(rows(&t), ["abc", left[0]], "{cut:?}");
    }
}

/// X44: a pane that grows brings back only lines that scrolled off.
#[test]
fn x44_deleted_lines_do_not_come_back_when_the_pane_grows() {
    let mut t = term(10, 3, b"a\r\nb\r\nc\r\nd\x1b[H\x1b[M");
    t.resize(Size::new(10, 5));
    assert_eq!(rows(&t), ["a", "c", "d", "", ""]);
    assert_eq!(at(&t), (1, 0));
    assert_eq!(t.scroll_position(), (0, 0));
}

/// X31 on the alternate screen: a cut takes the padding there too. The
/// screen does not reflow, so the rows look the same either way.
#[test]
fn x31_a_cut_on_the_alternate_screen_takes_the_padding() {
    let mut t = term(4, 4, "\x1b[?1049habc界\x1b[2;1H\x1b[L".as_bytes());
    assert!(!pads(&t, 0));
    t.resize(Size::new(8, 4));
    assert_eq!(rows(&t), ["abc", "", "界", ""]);
}

/// X31: padding written in the pen's background is a coloured blank once
/// the wrap is cut. Narrowing carries it as it would one printed, and
/// widening brings it back, so nothing on screen is lost.
#[test]
fn x31_coloured_padding_stays_a_coloured_blank_after_a_cut() {
    let mut t = term(4, 4, "\x1b[44mabc界\x1b[0m\x1b[2;1H\x1b[Lzz".as_bytes());
    t.resize(Size::new(2, 4));
    assert_eq!(rows(&t), ["ab", "c", "zz", "界"]);
    t.resize(Size::new(8, 4));
    assert_eq!(rows(&t), ["abc", "zz", "界", ""]);
    assert_eq!(cell(&t, 0, 3).bg, Color::Indexed(4));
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

/// X26: alacritty keeps a scrolled-back view's bottom line when the width
/// changes, so the line being read moves; flummux-term keeps the top one.
#[test]
fn x26_widening_keeps_the_top_line_of_a_scrolled_view() {
    let mut t = term(4, 2, b"Z\r\nABCDEF\r\nG\r\nH");
    t.scroll(2);
    assert_eq!(rows(&t), ["ABCD", "EF"]);
    t.resize(Size::new(8, 2));
    assert_eq!(rows(&t), ["ABCDEF", "G"]);
    assert_eq!(t.scroll_position(), (1, 2));
    t.resize(Size::new(4, 2));
    assert_eq!(rows(&t), ["ABCD", "EF"]);
    assert_eq!(t.scroll_position(), (2, 3));
}

/// X26: a top row in the middle of a wrapped line: the row that holds its
/// first cell after the change is the new top, widening and narrowing.
#[test]
fn x26_a_top_row_inside_a_wrapped_line_is_followed_to_its_first_cell() {
    let mut t = term(4, 3, b"Z\r\nABCDEFGHIJKLMN\r\nP\r\nQ\r\nR");
    t.scroll(3);
    assert_eq!(rows(&t), ["EFGH", "IJKL", "MN"]);
    t.resize(Size::new(8, 3));
    assert_eq!(rows(&t), ["ABCDEFGH", "IJKLMN", "P"]);
    assert_eq!(t.scroll_position(), (2, 3));

    let mut t = term(6, 2, b"Z\r\nABCDEFGHIJKLMN\r\nP\r\nQ");
    t.scroll(2);
    assert_eq!(rows(&t), ["GHIJKL", "MN"]);
    t.resize(Size::new(4, 2));
    assert_eq!(rows(&t), ["EFGH", "IJKL"]);
    assert_eq!(t.scroll_position(), (3, 5));
}

/// X26: lines that split or join above the view's top line leave it at
/// the top; those under it move the view with it.
#[test]
fn x26_joins_and_splits_above_the_view_leave_its_top_line_in_place() {
    let mut t = term(6, 2, b"abcdefgh\r\ntop\r\nmnopqrst\r\ny\r\nz");
    t.scroll(3);
    assert_eq!(rows(&t), ["top", "mnopqr"]);
    t.resize(Size::new(3, 2));
    assert_eq!(rows(&t), ["top", "mno"]);
    assert_eq!(t.scroll_position(), (4, 7));
    t.resize(Size::new(6, 2));
    assert_eq!(rows(&t), ["top", "mnopqr"]);
    assert_eq!(t.scroll_position(), (3, 5));
}

/// X26: lines the history limit drops above the top line, unsplit, leave
/// it at the top.
#[test]
fn x26_the_history_limit_dropping_older_lines_keeps_the_top_line() {
    let mut t = scrolled_back_under_two_full_lines();
    assert_eq!(rows(&t), ["top", "uvwxyz"]);
    t.resize(Size::new(3, 2));
    assert_eq!(rows(&t), ["top", "uvw"]);
    assert_eq!(t.scroll_position(), (2, 3));
}

/// X26: the primary screen behind the alternate one reflows with its view
/// back, and keeps its top line for when the program leaves.
#[test]
fn x26_the_primary_screen_keeps_its_top_line_behind_the_alternate_one() {
    let mut t = term(4, 2, b"Z\r\nABCDEF\r\nG\r\nH");
    t.scroll(2);
    t.feed(b"\x1b[?1049h");
    t.resize(Size::new(8, 2));
    t.feed(b"\x1b[?1049l");
    assert_eq!(rows(&t), ["ABCDEF", "G"]);
    assert_eq!(t.scroll_position(), (1, 2));
}

/// X26: a top row whose first cell is a wide character that does not fit
/// the row it would join keeps its own row: nothing of it moved.
#[test]
fn x26_a_wide_first_cell_that_cannot_join_keeps_its_row() {
    // At 2 columns: `ab`, `cd` (both wrapping), `中`. Widened to 5, `abcd`
    // has one column left, so `中` stays on its row and `abcd` gets padding.
    let mut t = term(2, 2, "abcd中\r\nx\r\ny".as_bytes());
    t.scroll(1);
    assert_eq!(rows(&t), ["中", "x"]);
    t.resize(Size::new(5, 2));
    assert_eq!(rows(&t), ["中", "x"]);
    assert_eq!(t.scroll_position(), (1, 2));
}

/// X26: a view at the live bottom stays there through a width change.
#[test]
fn x26_a_view_at_the_live_bottom_stays_there() {
    let mut t = term(4, 2, b"Z\r\nABCDEF\r\nG\r\nH");
    t.resize(Size::new(8, 2));
    assert_eq!(t.scroll_position(), (0, 2));
    t.resize(Size::new(3, 2));
    assert_eq!(rows(&t), ["G", "H"]);
    assert_eq!(t.scroll_position(), (0, 3));
}

/// X26: when the history limit drops the top line itself, the view shows
/// the oldest row kept.
#[test]
fn x26_a_top_line_the_history_limit_drops_leaves_the_view_on_the_oldest_row() {
    let mut t = Terminal::new(Size::new(6, 2), Config { history: 3 });
    t.feed(b"top\r\nabcdef\r\nghijkl\r\nm\r\nn");
    t.scroll(3);
    assert_eq!(rows(&t), ["top", "abcdef"]);
    t.resize(Size::new(3, 2));
    assert_eq!(rows(&t), ["def", "ghi"]);
    assert_eq!(t.scroll_position(), (3, 3));
}

/// X26: rows alone keep the top line already: fewer rows push lines into
/// history under it, more rows pull them back.
#[test]
fn x26_fewer_and_more_rows_keep_the_top_line() {
    let mut t = term(4, 3, b"a\r\nb\r\nc\r\nd\r\ne\r\nf\r\ng");
    t.scroll(2);
    assert_eq!(rows(&t), ["c", "d", "e"]);
    t.resize(Size::new(4, 2));
    assert_eq!(rows(&t), ["c", "d"]);
    assert_eq!(t.scroll_position(), (3, 5));
    t.resize(Size::new(4, 5));
    assert_eq!(rows(&t), ["c", "d", "e", "f", "g"]);
    assert_eq!(t.scroll_position(), (0, 2));
}

/// X26: more rows and fewer columns in one change, the rows added at least
/// the view's offset: the top line is kept, not the live bottom.
#[test]
fn x26_more_rows_and_fewer_columns_at_once_keep_the_top_line() {
    for (cols, top) in [(4, ["ABCD", "EF", "G", "H"]), (3, ["ABC", "DEF", "G", "H"])] {
        let mut t = term(8, 2, b"Z\r\nABCDEF\r\nG\r\nH\r\nI");
        t.scroll(2);
        assert_eq!(rows(&t), ["ABCDEF", "G"]);
        t.resize(Size::new(cols, 4));
        assert_eq!(rows(&t), top);
        assert_eq!(t.scroll_position(), (1, 2));
    }
}

/// X26: when too few rows are left under the top line after the change,
/// the view is on the live screen, with the line lower down.
#[test]
fn x26_a_top_line_with_too_few_rows_under_it_leaves_the_view_live() {
    let mut t = term(4, 3, b"Z\r\nAB\r\nCDEFGHIJKL");
    t.scroll(1);
    assert_eq!(rows(&t), ["AB", "CDEF", "GHIJ"]);
    t.resize(Size::new(12, 3));
    assert_eq!(rows(&t), ["Z", "AB", "CDEFGHIJKL"]);
    assert_eq!(t.scroll_position(), (0, 0));
}

/// A prompt as zsh 5 draws it, and draws it again after a resize.
const PROMPT: &str = "\r\x1b[0m\x1b[27m\x1b[24m\x1b[Jhost% \x1b[K";

/// The bytes of issue #249, as zsh 5 writes them: a `%` and a screen width
/// of spaces after output with no newline, which wrap, then the prompt on
/// the row they wrapped onto, cleared with ED 0. Drawing it again must not
/// reach the output (X36).
#[test]
fn x36_a_shell_prompt_keeps_off_the_output_above_when_widened() {
    let mark = format!("\x1b[1m\x1b[7m%\x1b[27m\x1b[1m\x1b[0m{:19}\r \r", "");
    let mut t = term(20, 4, format!("abc{mark}{PROMPT}").as_bytes());
    assert_eq!(rows(&t), ["abc%", "host%", "", ""]);
    t.resize(Size::new(30, 4));
    t.feed(PROMPT.as_bytes());
    assert_eq!(rows(&t), ["abc%", "host%", "", ""]);
    assert_eq!(at(&t), (1, 6));
}

/// X41: a prompt on the top row, as in a new pane or after Ctrl-L, is drawn
/// again at each resize, where tmux adds a copy of it to history each time.
#[test]
fn x41_a_shell_prompt_on_the_top_row_adds_no_history_when_resized() {
    let mut t = term(20, 4, format!("ls\x1b[H\x1b[J{PROMPT}").as_bytes());
    for rows in [5, 6, 5, 4] {
        t.resize(Size::new(20, rows));
        t.feed(PROMPT.as_bytes());
    }
    assert_eq!(rows(&t), ["host%", "", "", ""]);
    assert_eq!(t.scroll_position(), (0, 1));
}

/// A 10 x 3 terminal where `KLM` wrapped under `abcdefghij`, `edit` came
/// from the first column of its row, and `new` was then typed there.
fn x36_replaced(edit: &str) -> Terminal {
    term(10, 3, format!("abcdefghijKLM\r{edit}\rnew").as_bytes())
}

/// Asserts `edit` ends the line above, so that `new` and the cursor stay on
/// their own row when the screen widens (X36).
fn x36_cuts(edit: &str) {
    let mut t = x36_replaced(edit);
    t.resize(Size::new(20, 3));
    assert_eq!(rows(&t), ["abcdefghij", "new", ""], "{edit:?}");
    assert_eq!(at(&t), (1, 3), "{edit:?}");
}

/// X36: alacritty keeps the wrap when the row it continued onto is erased.
#[test]
fn x36_erasing_a_whole_row_ends_the_line_that_wrapped_onto_it() {
    for edit in [
        "\x1b[2K",
        "\x1b[5C\x1b[2K",
        "\x1b[K",
        "\x1b[J",
        "\x1b[10X",
        "\x1b[99X",
        "\x1b[99C\x1b[1K",
        "\x1b[41m\x1b[2K\x1b[0m",
    ] {
        x36_cuts(edit);
    }
}

/// X36: DCH of every cell clears the row, so it ends the line above too.
#[test]
fn x36_deleting_every_cell_of_a_row_ends_the_line_that_wrapped_onto_it() {
    x36_cuts("\x1b[10P");
    x36_cuts("\x1b[99P");
    x31_cut_under("\x1b[2;1H\x1b[4P");
}

/// X36 on the top row, and X44 for DL there: the line above is the newest
/// line of history.
#[test]
fn x36_clearing_the_top_row_ends_the_newest_line_of_history() {
    for edit in [
        "\x1b[1;1H\x1b[2K",
        "\x1b[1;2H\r\x1b[J",
        "\x1b[2;1H\x1b[1J",
        "\x1b[?3h",
        "\x1b[1;1H\x1b[M",
    ] {
        let bytes = format!("abcdefghijKLM\r\nx\r\ny{edit}\x1b[1;1Hnew\x1b[3;1Hend");
        let mut t = term(10, 3, bytes.as_bytes());
        assert_eq!(t.scroll_position(), (0, 1), "{edit:?}");
        t.resize(Size::new(20, 3));
        assert_eq!(rows(&t)[0], "new", "{edit:?}");
        t.scroll(1);
        assert_eq!(rows(&t)[..2], ["abcdefghij", "new"], "{edit:?}");
    }
}

/// ED 1 from the middle of the top row leaves the rest of that row, so the
/// newest line of history still continues onto it, as in tmux.
#[test]
fn x36_clearing_part_of_the_top_row_leaves_the_history_joined() {
    let bytes = b"abcdefghijKLM\r\nx\r\ny\x1b[1;2H\x1b[1J\x1b[1;1Hnew\x1b[3;1Hend";
    let mut t = term(10, 3, bytes);
    assert_eq!(t.scroll_position(), (0, 1));
    t.resize(Size::new(20, 3));
    assert_eq!(rows(&t), ["abcdefghijnew", "x", "end"]);
}

/// X36: a clear moves the rows in use into history and blanks what is left,
/// so a line that wrapped onto blanks ends there.
#[test]
fn x36_a_clear_ends_the_line_it_moves_into_history() {
    for clear in ["\x1b[2J\x1b[H", "\x1b[H\x1b[J"] {
        let bytes = format!("abcdefghij     {clear}new\x1b[3;1Hend");
        let mut t = term(10, 3, bytes.as_bytes());
        assert_eq!(t.scroll_position(), (0, 1), "{clear:?}");
        t.resize(Size::new(20, 3));
        assert_eq!(rows(&t), ["new", "", "end"], "{clear:?}");
        t.scroll(1);
        assert_eq!(rows(&t), ["abcdefghij", "new", ""], "{clear:?}");
    }
}

/// X36: the clear also ends a wrap that DCH moved along its row, which
/// narrowing to that column would bring back.
#[test]
fn x36_a_clear_ends_a_wrap_moved_along_its_row() {
    let mut t = term(10, 4, b"abcdefghij     \x1b[1;3H\x1b[P\x1b[2J");
    t.resize(Size::new(8, 4));
    assert_eq!(rows(&t), ["", "", "", ""]);
    assert_eq!(t.scroll_position(), (0, 2));
}

/// X36 with X31: the padding a wide character left goes with the wrap.
#[test]
fn x36_a_cleared_row_takes_the_padding_with_the_wrap() {
    for clear in ["\x1b[2K", "\x1b[K", "\x1b[J", "\x1b[4X"] {
        x31_cut_under(&format!("\x1b[2;1H{clear}"));
    }
}

#[test]
fn x36_erasing_the_only_cell_of_a_one_column_row_cuts() {
    let mut t = term(1, 3, b"ab\r\x1b[Xz");
    t.resize(Size::new(20, 3));
    assert_eq!(rows(&t), ["a", "z", ""]);
}

/// X36: where the row is one cell, ICH clears all of it, as in tmux.
#[test]
fn x36_inserting_in_the_only_cell_of_a_one_column_row_cuts() {
    let mut t = term(1, 3, b"ab\r\x1b[@z");
    t.resize(Size::new(20, 3));
    assert_eq!(rows(&t), ["a", "z", ""]);
}

/// Only a row cleared whole by one sequence ends the line above, as in
/// tmux. ICH does not, on a row of more than one column.
#[test]
fn x36_a_row_not_cleared_whole_still_continues_the_line_above() {
    for edit in [
        "",
        "\x1b[9X",
        "\x1b[C\x1b[K",
        "\x1b[4C\x1b[1K",
        "\x1b[4C\x1b[1K\x1b[K",
        "\x1b[9P",
        "\x1b[4C\x1b[99P",
        "\x1b[99@",
    ] {
        let mut t = x36_replaced(edit);
        t.resize(Size::new(20, 3));
        assert_eq!(rows(&t), ["abcdefghijnew", "", ""], "{edit:?}");
    }
}

#[test]
fn x36_clears_and_deletes_on_the_alternate_screen_leave_the_history_joined() {
    let bytes = b"abcdefghijKLM\r\nx\r\ny\x1b[?1049h\x1b[2J\x1b[1;1H\x1b[2K\x1b[J\x1b[M\x1b[?1049l";
    let mut t = term(10, 3, bytes);
    t.resize(Size::new(20, 3));
    assert_eq!(rows(&t), ["abcdefghijKLM", "x", "y"]);
}

/// X37 with X36: a reset clears the row the newest line of history wrapped
/// onto, whether that line was on the screen or in history already.
#[test]
fn x37_a_reset_ends_the_line_it_leaves_newest_in_history() {
    for bytes in [
        "aaaabb\r  \x1bcx",
        "aaaabb\r\nc\r\nd\x1b[1;1H  \x1b[2;1H \x1b[3;1H \x1bcx",
    ] {
        let mut t = term(4, 3, bytes.as_bytes());
        assert_eq!(t.scroll_position(), (0, 1), "{bytes:?}");
        t.resize(Size::new(8, 3));
        assert_eq!(rows(&t), ["x", "", ""], "{bytes:?}");
        t.scroll(1);
        assert_eq!(rows(&t), ["aaaa", "x", ""], "{bytes:?}");
    }
}
