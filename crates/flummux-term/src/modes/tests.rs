use flummux_protocol::CellWidth;

use crate::testing::{at, cell, term, text};

#[test]
fn with_wrap_off_the_last_column_is_overwritten() {
    let t = term(5, 3, b"\x1b[?7labcdefgh\r\nij");
    assert_eq!(text(&t, 0), "abcdh");
    assert_eq!(text(&t, 1), "ij");
    assert_eq!(at(&t), (1, 2));
}

#[test]
fn wrap_on_again_wraps_from_the_pending_state() {
    let t = term(5, 3, b"\x1b[?7labcdef\x1b[?7hg");
    assert_eq!(text(&t, 0), "abcdf");
    assert_eq!(text(&t, 1), "g");
}

#[test]
fn a_wide_char_at_the_last_column_with_wrap_off_prints_nothing() {
    let t = term(5, 2, "\x1b[?7labcd中x".as_bytes());
    assert_eq!(text(&t, 0), "abcdx");
    assert_eq!(cell(&t, 0, 4).width, CellWidth::Normal);
    assert_eq!(text(&t, 1), "");
}

#[test]
fn a_tab_with_wrap_off_and_a_wrap_pending_does_nothing() {
    let t = term(5, 2, b"\x1b[?7labcde\tf");
    assert_eq!(text(&t, 0), "abcdf");
    assert_eq!(text(&t, 1), "");
}

#[test]
fn modes_are_a_list_and_unknown_ones_are_ignored() {
    let t = term(5, 2, b"\x1b[?7;9999labcdefg");
    assert_eq!(text(&t, 0), "abcdg");
}

#[test]
fn setting_origin_mode_homes_the_cursor_to_the_region() {
    let t = term(10, 5, b"\x1b[2;4r\x1b[4;4H\x1b[?6h");
    assert_eq!(at(&t), (1, 0));
}

#[test]
fn x14_resetting_origin_mode_homes_the_cursor() {
    let t = term(10, 5, b"\x1b[2;4r\x1b[?6h\x1b[3;3H\x1b[?6l");
    assert_eq!(at(&t), (0, 0));
}

#[test]
fn cup_and_vpa_count_from_the_region_and_stop_at_its_edges() {
    let t = term(10, 5, b"\x1b[2;4r\x1b[?6h\x1b[2;3Hx\x1b[99;99Hy\x1b[1dz");
    assert_eq!(text(&t, 2), "  x");
    assert_eq!(text(&t, 3), "         y");
    assert_eq!(text(&t, 1), "         z");
}

/// X11: alacritty adds the region's top a second time to a move that starts from
/// the cursor's own row, so in origin mode these jump to the region's
/// bottom. flummux-term keeps them inside the region, relative to where
/// the cursor is.
#[test]
fn x11_relative_moves_in_origin_mode_stay_in_the_region() {
    let t = term(10, 6, b"\x1b[3;5r\x1b[?6h\x1b[Ba\x1b[99Bb\x1b[99Ac\x1b[5Gd");
    assert_eq!(text(&t, 3), "a");
    assert_eq!(text(&t, 4), " b");
    assert_eq!(text(&t, 2), "  c d");
    let t = term(10, 6, b"\x1b[3;5r\x1b[?6h\x1b[9Ea\x1b[9Fb");
    assert_eq!(text(&t, 4), "a");
    assert_eq!(text(&t, 2), "b");
}

#[test]
fn origin_mode_applies_to_a_region_set_while_it_is_on() {
    let t = term(10, 5, b"\x1b[?6h\x1b[2;4r\x1b[1;1Hx");
    assert_eq!(text(&t, 1), "x");
}
