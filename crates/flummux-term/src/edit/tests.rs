use crate::testing::{at, cell, term, text};
use flummux_protocol::CellWidth;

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
