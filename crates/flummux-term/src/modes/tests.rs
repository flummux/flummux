use flummux_protocol::CellWidth;

use crate::MouseMode;
use crate::testing::{at, cell, rows, term, text};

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

#[test]
fn each_private_mode_sets_and_resets_its_flag() {
    let modes = |bytes: &str| term(10, 3, bytes.as_bytes()).modes();
    assert!(modes("\x1b[?1h").app_cursor);
    assert!(!modes("\x1b[?1h\x1b[?1l").app_cursor);
    assert!(modes("\x1b[?1004h").focus_events);
    assert!(!modes("\x1b[?1004h\x1b[?1004l").focus_events);
    assert!(modes("\x1b[?1006h").sgr_mouse);
    assert!(!modes("\x1b[?1006h\x1b[?1006l").sgr_mouse);
    assert!(modes("\x1b[?2004h").bracketed_paste);
    assert!(!modes("\x1b[?2004h\x1b[?2004l").bracketed_paste);
}

#[test]
fn the_keypad_follows_escape_equals_and_escape_greater_than() {
    assert!(term(10, 3, b"\x1b=").modes().app_keypad);
    assert!(!term(10, 3, b"\x1b=\x1b>").modes().app_keypad);
}

#[test]
fn the_cursor_hides_and_shows() {
    assert!(!term(10, 3, b"\x1b[?25l").cursor().visible);
    assert!(term(10, 3, b"\x1b[?25l\x1b[?25h").cursor().visible);
}

#[test]
fn setting_a_mouse_mode_replaces_the_one_before() {
    let mouse = |bytes: &[u8]| term(10, 3, bytes).modes().mouse;
    assert_eq!(mouse(b"\x1b[?1000h"), MouseMode::Click);
    assert_eq!(mouse(b"\x1b[?1000h\x1b[?1002h"), MouseMode::Drag);
    assert_eq!(mouse(b"\x1b[?1002h\x1b[?1003h"), MouseMode::Motion);
    assert_eq!(mouse(b"\x1b[?1003h\x1b[?1000h"), MouseMode::Click);
    assert_eq!(mouse(b"\x1b[?1000;1003h"), MouseMode::Motion);
}

#[test]
fn resetting_a_mouse_mode_that_is_not_current_changes_nothing() {
    let mouse = |bytes: &[u8]| term(10, 3, bytes).modes().mouse;
    assert_eq!(
        mouse(b"\x1b[?1003h\x1b[?1000l\x1b[?1002l"),
        MouseMode::Motion
    );
    assert_eq!(mouse(b"\x1b[?1003h\x1b[?1003l"), MouseMode::Off);
}

#[test]
fn the_sgr_and_utf8_mouse_encodings_replace_one_another() {
    let sgr = |bytes: &[u8]| term(10, 3, bytes).modes().sgr_mouse;
    assert!(sgr(b"\x1b[?1006h"));
    assert!(!sgr(b"\x1b[?1006h\x1b[?1005h"));
    assert!(sgr(b"\x1b[?1005h\x1b[?1006h"));
    assert!(!sgr(b"\x1b[?1006h\x1b[?1005h\x1b[?1005l"));
}

#[test]
fn a_full_reset_returns_every_mode_to_its_default() {
    let t = term(
        10,
        3,
        b"\x1b[?1;1000;1004;1006;2004h\x1b=\x1b[?25l\x1b[?1049h\x1bc",
    );
    assert_eq!(t.modes(), crate::Modes::default());
    assert!(t.cursor().visible);
}

/// Feeds `bytes` to a fresh 10 by 3 terminal and returns what it wrote back.
fn answers(bytes: &[u8]) -> String {
    crate::testing::replies(10, 3, bytes)
}

#[test]
fn synchronized_output_is_recorded_and_answered_but_holds_nothing_back() {
    assert_eq!(answers(b"\x1b[?2026$p"), "\x1b[?2026;2$y");
    assert_eq!(
        answers(b"\x1b[?2026hab\x1b[6n\x1b[?2026$p"),
        "\x1b[1;3R\x1b[?2026;1$y"
    );
    assert_eq!(
        answers(b"\x1b[?2026h\x1b[?2026l\x1b[?2026$p"),
        "\x1b[?2026;2$y"
    );
    assert_eq!(text(&term(10, 3, b"\x1b[?2026hab"), 0), "ab");
}

#[test]
fn mode_queries_answer_set_reset_and_unsupported() {
    assert_eq!(answers(b"\x1b[?25$p"), "\x1b[?25;1$y");
    assert_eq!(answers(b"\x1b[?1$p"), "\x1b[?1;2$y");
    assert_eq!(answers(b"\x1b[?3$p"), "\x1b[?3;0$y");
    assert_eq!(answers(b"\x1b[?9999$p"), "\x1b[?9999;0$y");
    assert_eq!(answers(b"\x1b[$p"), "\x1b[0;0$y");
    assert_eq!(answers(b"\x1b[4$p"), "\x1b[4;2$y");
    assert_eq!(answers(b"\x1b[4h\x1b[4$p"), "\x1b[4;1$y");
    assert_eq!(answers(b"\x1b[20$p"), "\x1b[20;2$y");
    assert_eq!(
        answers(b"\x1b[?1007$p\x1b[?1042$p"),
        "\x1b[?1007;1$y\x1b[?1042;1$y"
    );
}

#[test]
fn the_cursor_style_makes_the_cursor_blink_for_odd_styles() {
    assert_eq!(
        answers(b"\x1b[1 q\x1b[?12$p\x1b[2 q\x1b[?12$p"),
        "\x1b[?12;1$y\x1b[?12;2$y"
    );
    assert_eq!(
        answers(b"\x1b[5 q\x1b[7 q\x1b[?12$p\x1b[0 q\x1b[?12$p"),
        "\x1b[?12;1$y\x1b[?12;2$y"
    );
}

#[test]
fn column_mode_clears_the_screen_and_the_region_and_homes_the_cursor() {
    let t = term(6, 4, b"abc\r\ndef\x1b[2;3r\x1b[2;2H\x1b[?3h");
    assert_eq!(rows(&t), ["", "", "", ""]);
    assert_eq!(at(&t), (0, 0));
    let t = term(6, 4, b"\x1b[2;3r\x1b[?3l\x1b[4;1H\n\x1b[Hx");
    assert_eq!(text(&t, 0), "x");
    assert_eq!(at(&t), (0, 1));
}
