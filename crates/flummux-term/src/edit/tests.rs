use flummux_protocol::CellWidth;

use crate::testing::{at, cell, rows, term, text};

/// Five full rows of ten columns, `a` to `e`, with no wrap pending.
const FIVE_ROWS: &[u8] = b"\x1b[1;1Haaaaaaaaaa\x1b[2;1Hbbbbbbbbbb\x1b[3;1Hcccccccccc\
\x1b[4;1Hdddddddddd\x1b[5;1Heeeeeeeeee";

/// X7: alacritty leaves row 0 alone when the cursor is on row 1.
#[test]
fn x7_ed_above_on_the_second_row_clears_the_first() {
    let t = term(10, 5, &[FIVE_ROWS, b"\x1b[2;5H\x1b[1J"].concat());
    assert_eq!(text(&t, 0), "");
    assert_eq!(text(&t, 1), "     bbbbb");
    assert_eq!(text(&t, 2), "cccccccccc");
}

/// X8: alacritty blanks cells left of the cursor when the count runs past
/// the end of the row.
#[test]
fn x8_dch_past_the_edge_keeps_the_cells_before_the_cursor() {
    let t = term(10, 2, b"abcdefghij\x1b[1;5H\x1b[99P");
    assert_eq!(text(&t, 0), "abcd");
    assert_eq!(at(&t), (0, 4));
}

/// X9: alacritty keeps the erased half's spacer as hidden state, and
/// printing over it later blanks the cell before it.
#[test]
fn x9_printing_over_a_half_erased_wide_char_is_printing_on_blanks() {
    let t = term(10, 2, "中\x1b[1G\x1b[Xxy".as_bytes());
    assert_eq!(text(&t, 0), "xy");
    assert_eq!(cell(&t, 0, 1).width, CellWidth::Normal);
}

#[test]
fn erasing_half_a_wide_char_blanks_both_halves() {
    let t = term(10, 2, "a中\x1b[3G\x1b[X".as_bytes());
    assert_eq!(text(&t, 0), "a");
    assert_eq!(cell(&t, 0, 1).width, CellWidth::Normal);
    assert_eq!(cell(&t, 0, 2).width, CellWidth::Normal);
}

#[test]
fn ich_and_dch_clamp_to_the_row() {
    let t = term(
        10,
        2,
        b"abcdefghij\x1b[1;5H\x1b[99@\x1b[2;1Habcdefghij\x1b[2;5H\x1b[3P",
    );
    assert_eq!(text(&t, 0), "abcd");
    assert_eq!(text(&t, 1), "abcdhij");
}

#[test]
fn decstbm_sets_the_region_and_homes_the_cursor() {
    let t = term(10, 5, &[FIVE_ROWS, b"\x1b[3;5H\x1b[2;4r\x1b[Sx"].concat());
    assert_eq!(
        rows(&t),
        ["xaaaaaaaaa", "cccccccccc", "dddddddddd", "", "eeeeeeeeee"]
    );
    assert_eq!(at(&t), (0, 1));
}

#[test]
fn decstbm_ignores_a_region_of_fewer_than_two_rows() {
    let t = term(10, 5, b"\x1b[2;4r\x1b[3;3r\x1b[4;2r\x1b[3;5H\x1b[Sx");
    assert_eq!(at(&t), (2, 5));
    let t = term(10, 5, &[FIVE_ROWS, b"\x1b[2;4r\x1b[3;3r\x1b[S"].concat());
    assert_eq!(text(&t, 0), "aaaaaaaaaa");
    assert_eq!(text(&t, 1), "cccccccccc");
}

#[test]
fn decstbm_clamps_the_bottom_to_the_screen_and_defaults_to_all_of_it() {
    let t = term(10, 5, &[FIVE_ROWS, b"\x1b[2;99r\x1b[S"].concat());
    assert_eq!(text(&t, 0), "aaaaaaaaaa");
    assert_eq!(text(&t, 3), "eeeeeeeeee");
    assert_eq!(text(&t, 4), "");
    let t = term(10, 5, &[FIVE_ROWS, b"\x1b[2;4r\x1b[r\x1b[S"].concat());
    assert_eq!(text(&t, 0), "bbbbbbbbbb");
    assert_eq!(text(&t, 4), "");
}

#[test]
fn a_region_below_the_screen_is_empty_and_scrolls_nothing() {
    let t = term(
        10,
        5,
        &[FIVE_ROWS, b"\x1b[30;99r\x1b[S\x1b[T\x1b[5;1H\n"].concat(),
    );
    assert_eq!(text(&t, 0), "aaaaaaaaaa");
    assert_eq!(text(&t, 4), "eeeeeeeeee");
}

#[test]
fn a_line_feed_scrolls_only_the_region() {
    let t = term(10, 5, &[FIVE_ROWS, b"\x1b[2;4r\x1b[4;1H\n"].concat());
    assert_eq!(
        rows(&t),
        ["aaaaaaaaaa", "cccccccccc", "dddddddddd", "", "eeeeeeeeee"]
    );
    assert_eq!(at(&t), (3, 0));
}

#[test]
fn index_below_the_region_stops_at_the_screen_bottom() {
    let t = term(10, 5, b"\x1b[2;3r\x1b[5;1H\x1bD\x1bD");
    assert_eq!(at(&t), (4, 0));
}

#[test]
fn reverse_index_at_the_region_top_scrolls_down() {
    let t = term(10, 5, &[FIVE_ROWS, b"\x1b[2;4r\x1b[2;1H\x1bM"].concat());
    assert_eq!(text(&t, 1), "");
    assert_eq!(text(&t, 2), "bbbbbbbbbb");
    assert_eq!(text(&t, 3), "cccccccccc");
    assert_eq!(text(&t, 4), "eeeeeeeeee");
}

#[test]
fn reverse_index_elsewhere_moves_up_and_stops_at_the_first_row() {
    let t = term(10, 5, b"\x1b[2;4r\x1b[3;1H\x1bM");
    assert_eq!(at(&t), (1, 0));
    let t = term(10, 5, b"\x1b[2;4r\x1b[1;1H\x1bM");
    assert_eq!(at(&t), (0, 0));
}

#[test]
fn next_line_is_a_line_feed_and_a_carriage_return() {
    let t = term(10, 3, b"ab\x1bEc");
    assert_eq!(text(&t, 1), "c");
}

#[test]
fn su_and_sd_clamp_their_counts_to_the_region() {
    let t = term(10, 5, &[FIVE_ROWS, b"\x1b[2;4r\x1b[99S"].concat());
    assert_eq!(text(&t, 0), "aaaaaaaaaa");
    assert_eq!(text(&t, 1), "");
    assert_eq!(text(&t, 3), "");
    assert_eq!(text(&t, 4), "eeeeeeeeee");
    let t = term(10, 5, &[FIVE_ROWS, b"\x1b[2;4r\x1b[2T"].concat());
    assert_eq!(text(&t, 1), "");
    assert_eq!(text(&t, 2), "");
    assert_eq!(text(&t, 3), "bbbbbbbbbb");
}

#[test]
fn decaln_fills_the_screen_with_e() {
    let t = term(4, 3, "中ab\x1b[2;3H\x1b#8".as_bytes());
    assert_eq!(rows(&t), ["EEEE", "EEEE", "EEEE"]);
}

/// X13: alacritty leaves the margins and the cursor alone.
#[test]
fn x13_decaln_resets_the_region_and_homes_the_cursor() {
    let t = term(4, 4, b"\x1b[2;3r\x1b[3;3H\x1b#8");
    assert_eq!(at(&t), (0, 0));
    let t = term(4, 4, b"\x1b[2;3r\x1b[3;3H\x1b#8\x1b[4;1H\n");
    assert_eq!(rows(&t), ["EEEE", "EEEE", "EEEE", ""]);
    let t = term(4, 4, b"\x1b[2;3r\x1b[?6h\x1b#8\x1b[2;2Hx");
    assert_eq!(text(&t, 1), "ExEE");
}
