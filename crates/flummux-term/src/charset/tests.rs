use crate::testing::{term, text};

#[test]
fn graphics_draws_boxes() {
    let t = term(10, 3, b"\x1b(0lqqk\r\nx  x\r\nmqqj");
    assert_eq!(text(&t, 0), "┌──┐");
    assert_eq!(text(&t, 1), "│  │");
    assert_eq!(text(&t, 2), "└──┘");
}

#[test]
fn graphics_changes_only_0x5f_to_0x7e() {
    let t = term(40, 1, b"\x1b(0^_`~\x7f ?@Zaz{}\x1b(B");
    assert_eq!(text(&t, 0), "^ ◆· ?@Z▒≥π£");
}

#[test]
fn designating_ascii_restores_plain_text() {
    let t = term(10, 1, b"\x1b(0q\x1b(Bq");
    assert_eq!(text(&t, 0), "─q");
}

#[test]
fn so_and_si_shift_between_g1_and_g0() {
    let t = term(10, 1, b"\x1b)0q\x0eq\x0fq");
    assert_eq!(text(&t, 0), "q─q");
}

#[test]
fn g2_and_g3_are_set_but_never_shifted_to() {
    let t = term(10, 1, b"\x1b*0\x1b+0\x0eqq\x0fq");
    assert_eq!(text(&t, 0), "qqq");
}

#[test]
fn other_designations_leave_graphics_on() {
    let t = term(10, 1, b"\x1b(0\x1b(Aq\x1b(2q\x1b%0q\x1b((0q");
    assert_eq!(text(&t, 0), "────");
}

#[test]
fn other_designations_leave_ascii_on() {
    let t = term(10, 1, b"\x1b(B\x1b(Aq\x1b(2q\x1b%0q\x1b((0q\x1b(1q");
    assert_eq!(text(&t, 0), "qqqqq");
}

#[test]
fn a_wide_char_is_not_mapped() {
    let t = term(10, 1, "\x1b(0中q".as_bytes());
    assert_eq!(text(&t, 0), "中 ─");
}
