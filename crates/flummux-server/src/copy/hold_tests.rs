//! Which cells of selected lines are highlighted, where a drag takes hold of
//! a selection, and which of its ends it moves.

use flummux_config::ModeKeys::{self, Emacs, Vi};
use flummux_protocol::Size;

use super::tests::{PERSON, copy_of, ctx, painted};
use super::{AtCell, CopyAction, CopyMode, Pos, RectChange};

const KEYS: [ModeKeys; 2] = [Vi, Emacs];
const TEXT: &[u8] = b"abcdefghij\r\nklmnopqrst\r\nuvwxyz\r\n0123456789";
const WRAPPED: &[u8] = b"aaaa bbbbbbbbbbbbbbbbbbbbcccc\r\nsecond\r\nthird";
const BLANK: &[u8] = b"one two\r\n\r\nthree\r\nfour";
const LINE: &[&str] = &["select-line"];
const DOWN: &[&str] = &["select-line", "cursor-down"];
const TWO_DOWN: &[&str] = &["select-line", "cursor-down", "cursor-down"];
const UP: &[&str] = &["select-line", "cursor-up"];
const TWO_UP: &[&str] = &["select-line", "cursor-up", "cursor-up"];
const RECT: &[&str] = &["select-line", "rectangle-toggle"];
const RECT_DOWN: &[&str] = &["select-line", "rectangle-toggle", "cursor-down"];
const RECT_UP: &[&str] = &["select-line", "rectangle-toggle", "cursor-up"];

fn at(line: usize, col: u16) -> Pos {
    Pos { line, col }
}

/// Where a drag pressed right of the `len` cells of `line`'s text begins a
/// selection: as far right as the cursor may rest.
fn past_text(keys: ModeKeys, line: usize, len: u16) -> Pos {
    at(line, len - u16::from(keys == Vi))
}

/// A 20 by 4 copy of `output` under `keys`, after the copy-mode commands
/// `steps` with the cursor on `from`.
fn copy_after(output: &[u8], keys: ModeKeys, from: Pos, steps: &[&str]) -> CopyMode {
    let k = ctx(4, keys);
    let mut c = copy_of(20, 4, 0, output);
    c.move_to(from, &k);
    for step in steps {
        c.act(CopyAction::from_name(step).unwrap(), 1, &k, PERSON);
    }
    c
}

/// [`copy_after`], then a selection begun at `begin`, its cursor moved to
/// `end`.
fn selected(output: &[u8], keys: ModeKeys, steps: &[&str], begin: Pos, end: Pos) -> CopyMode {
    let mut c = copy_after(output, keys, begin, steps);
    c.begin_selection();
    c.move_to(end, &ctx(4, keys));
    c
}

/// Checks how many cells from column 0 are highlighted on each row of `c` on
/// a pane `cols` wide.
fn assert_widths(c: &CopyMode, cols: u16, keys: ModeKeys, widths: &[usize], case: &str) {
    let rows = u16::try_from(widths.len()).unwrap();
    let want: Vec<Vec<usize>> = widths.iter().map(|&width| (0..width).collect()).collect();
    assert_eq!(painted(c, Size::new(cols, rows), keys), want, "{case}");
}

/// The selection's anchor and cursor after a drag from `press` to `to`:
/// `act_at` with `BeginSelection` at `press`, then with `Move` at `to`.
fn dragged(c: &mut CopyMode, keys: ModeKeys, press: Pos, to: Pos) -> (Pos, Pos) {
    let k = ctx(4, keys);
    c.act_at(press, AtCell::BeginSelection, &k);
    c.act_at(to, AtCell::Move, &k);
    (c.selection().unwrap().anchor, c.cursor())
}

/// Whether a drag from `press` takes hold of the selection in `c`.
fn holds_at(c: &CopyMode, keys: ModeKeys, press: Pos) -> bool {
    let mut pressed = c.clone();
    pressed.act_at(press, AtCell::BeginSelection, &ctx(4, keys));
    pressed.selections() == c.selections()
}

#[test]
fn a_drag_on_a_selection_moves_its_nearer_end_and_the_one_it_began_at_on_a_tie() {
    let (left, right, to) = (at(0, 2), at(0, 6), at(1, 8));
    for keys in KEYS {
        for (begin, end) in [(left, right), (right, left)] {
            for swap in [false, true] {
                for (col, stays) in [
                    (1, at(0, 1)),
                    (2, right),
                    (3, right),
                    (4, end),
                    (5, left),
                    (6, left),
                    (7, at(0, 7)),
                ] {
                    let mut c = selected(TEXT, keys, &[], begin, end);
                    if swap {
                        c.other_end(&ctx(4, keys));
                    }
                    let before = c.selections();
                    let case = format!("{keys:?}, {begin:?}, {swap}, {col}");
                    let ends = dragged(&mut c, keys, at(0, col), to);
                    assert_eq!(ends, (stays, to), "{case}");
                    let same = c.selections() == before;
                    assert_eq!(same, (2..=6).contains(&col), "{case}");
                }
            }
        }
    }
}

#[test]
fn a_drag_takes_hold_on_every_row_between_the_ends() {
    let (begin, end, to) = (at(0, 6), at(2, 3), at(3, 1));
    for keys in KEYS {
        for (press, stays) in [
            (at(0, 5), at(0, 5)),
            (at(0, 15), end),
            (at(1, 0), end),
            (at(1, 9), begin),
            (at(1, 15), begin),
            (at(1, 40), begin),
            (at(2, 0), begin),
            (at(2, 3), begin),
            (at(2, 4), at(2, 4)),
            (at(2, 40), past_text(keys, 2, 6)),
        ] {
            let mut c = selected(TEXT, keys, &[], begin, end);
            let ends = dragged(&mut c, keys, press, to);
            assert_eq!(ends, (stays, to), "{keys:?}, {press:?}");
        }
    }
}

#[test]
fn a_drag_on_a_rectangle_moves_the_corner_nearer_in_reading_order() {
    let to = at(3, 9);
    for keys in KEYS {
        for (begin, end) in [(at(0, 2), at(2, 6)), (at(0, 6), at(2, 2))] {
            for (press, stays) in [
                (at(0, 2), end),
                (at(0, 6), end),
                (at(1, 2), end),
                (at(1, 4), end),
                (at(1, 6), begin),
                (at(2, 2), begin),
                (at(2, 6), begin),
                (at(1, 1), at(1, 1)),
                (at(1, 7), at(1, 7)),
            ] {
                let mut c = selected(TEXT, keys, &["rectangle-on"], begin, end);
                let ends = dragged(&mut c, keys, press, to);
                assert_eq!(ends, (stays, to), "{keys:?}, {begin:?}, {press:?}");
                assert!(c.rect());
            }
        }
    }
}

#[test]
fn a_drag_on_a_word_goes_on_by_character() {
    for (keys, cols) in [
        (Vi, [(3, 3), (4, 7), (5, 7), (6, 4), (7, 4), (8, 8)]),
        (Emacs, [(3, 3), (4, 8), (6, 8), (7, 4), (8, 4), (9, 9)]),
    ] {
        for (press, stays) in cols {
            let text = b"aaa bbbb cc\r\nxyz";
            let mut c = copy_after(text, keys, at(0, 5), &["select-word"]);
            let ends = dragged(&mut c, keys, at(0, press), at(1, 1));
            assert_eq!(ends, (at(0, stays), at(1, 1)), "{keys:?}, {press}");
        }
    }
}

#[test]
fn a_drag_on_selected_lines_goes_on_by_character_from_the_lines_ends() {
    let to = at(3, 1);
    let (line, down, up) = (
        &["select-line"][..],
        &["select-line", "cursor-down"][..],
        &["select-line", "cursor-up"][..],
    );
    let up_from_below = &["cursor-down", "select-line", "cursor-up", "cursor-up"][..];
    for keys in KEYS {
        for (output, steps, press, stays) in [
            (TEXT, line, at(1, 0), at(1, 10)),
            (TEXT, line, at(1, 5), at(1, 10)),
            (TEXT, line, at(1, 6), at(1, 0)),
            (TEXT, line, at(1, 10), at(1, 0)),
            (TEXT, line, at(1, 11), past_text(keys, 1, 10)),
            (TEXT, line, at(2, 0), at(2, 0)),
            (TEXT, down, at(1, 15), at(1, 0)),
            (TEXT, down, at(2, 6), at(1, 0)),
            (TEXT, down, at(2, 7), past_text(keys, 2, 6)),
            (TEXT, up, at(0, 15), at(1, 10)),
            (TEXT, up, at(1, 0), at(0, 0)),
            (TEXT, up_from_below, at(1, 3), at(2, 6)),
            (TEXT, up_from_below, at(1, 4), at(0, 0)),
            (WRAPPED, line, at(0, 0), at(1, 9)),
            (WRAPPED, line, at(0, 19), at(0, 0)),
        ] {
            let mut c = copy_after(output, keys, at(1, 4), steps);
            let ends = dragged(&mut c, keys, press, to);
            let case = format!("{keys:?}, {steps:?}, {press:?}");
            assert_eq!(ends, (stays, to), "{case}");
            assert!(!c.selection().unwrap().lines, "{case}");
        }
    }
}

#[test]
fn a_drag_on_selected_lines_with_the_rectangle_setting_on_makes_a_rectangle() {
    let to = at(3, 3);
    for keys in KEYS {
        for (press, stays) in [
            (at(1, 3), at(2, 6)),
            (at(2, 6), at(1, 0)),
            (at(1, 9), at(1, 9)),
            (at(2, 9), at(2, 9)),
        ] {
            let steps = ["select-line", "rectangle-toggle", "cursor-down"];
            let mut c = copy_after(TEXT, keys, at(1, 4), &steps);
            let ends = dragged(&mut c, keys, press, to);
            assert_eq!(ends, (stays, to), "{keys:?}, {press:?}");
            assert!(c.selects_rect(), "{keys:?}, {press:?}");
        }
    }
}

#[test]
fn the_halves_of_a_wide_character_are_cells_of_their_own() {
    let wide = "漢字cd\r\nklmnopqrst".as_bytes();
    let to = at(1, 3);
    for keys in KEYS {
        for (begin, end) in [(at(0, 0), at(0, 2)), (at(0, 2), at(0, 0))] {
            for (press, stays) in [(0, at(0, 2)), (1, end), (2, at(0, 0)), (3, at(0, 2))] {
                let mut c = selected(wide, keys, &[], begin, end);
                let before = c.selections();
                let ends = dragged(&mut c, keys, at(0, press), to);
                let case = format!("{keys:?}, {begin:?}, {press}");
                assert_eq!(ends, (stays, to), "{case}");
                assert_eq!(c.selections() == before, press < 3, "{case}");
            }
        }
    }
}

#[test]
fn the_end_a_selection_began_at_is_remembered_through_a_drag() {
    for keys in KEYS {
        let mut c = selected(TEXT, keys, &[], at(0, 2), at(0, 6));
        dragged(&mut c, keys, at(0, 2), at(0, 4));
        let ends = dragged(&mut c, keys, at(0, 5), at(1, 8));
        assert_eq!(ends, (at(0, 6), at(1, 8)), "{keys:?}");
    }
}

#[test]
fn selected_lines_keep_their_newline_when_their_start_is_dragged() {
    for (keys, end) in [(Vi, "\n"), (Emacs, "")] {
        let mut c = copy_after(TEXT, keys, at(1, 4), &["select-line"]);
        for (press, to, text) in [
            (at(1, 0), at(1, 4), "opqrst"),
            (at(1, 4), at(0, 8), "ij\nklmnopqrst"),
        ] {
            dragged(&mut c, keys, press, to);
            let copied = c.selection_text(keys, usize::MAX);
            assert_eq!(copied, format!("{text}{end}"), "{keys:?}");
        }
    }
}

#[test]
fn a_rectangle_turned_off_past_the_text_copies_the_newline_under_vi_keys() {
    for (keys, end) in [(Vi, "\n"), (Emacs, "")] {
        let k = ctx(4, keys);
        let mut c = copy_after(TEXT, keys, at(0, 0), &["rectangle-on"]);
        dragged(&mut c, keys, at(2, 9), at(1, 0));
        c.act(CopyAction::Rect(RectChange::Off), 1, &k, PERSON);
        let copied = c.selection_text(keys, usize::MAX);
        assert_eq!(copied, format!("klmnopqrst\nuvwxyz{end}"), "{keys:?}");
    }
}

#[test]
fn a_rectangle_turned_off_at_the_edge_of_a_wrapped_row_copies_no_newline() {
    let output = b"aaaa bbbbbbbbbbbbbbbbbbbbcccc";
    for keys in KEYS {
        let mut c = selected(output, keys, &["rectangle-on"], at(0, 0), at(0, 20));
        assert_eq!(c.cursor(), at(0, 20), "{keys:?}");
        for step in ["other-end", "rectangle-off"] {
            let action = CopyAction::from_name(step).unwrap();
            c.act(action, 1, &ctx(4, keys), PERSON);
        }
        let copied = c.selection_text(keys, usize::MAX);
        assert_eq!(copied, "aaaa bbbbbbbbbbbbbbb", "{keys:?}");
    }
}

#[test]
fn the_newline_of_a_blank_last_line_stays_too() {
    for (keys, text) in [(Vi, "wo\n\n"), (Emacs, "wo\n")] {
        let steps = ["select-line", "cursor-down"];
        let mut c = copy_after(b"one\r\ntwo\r\n\r\nend", keys, at(1, 0), &steps);
        dragged(&mut c, keys, at(1, 0), at(1, 1));
        assert_eq!(c.selection_text(keys, usize::MAX), text, "{keys:?}");
    }
}

#[test]
fn selected_lines_are_highlighted_to_the_end_of_the_last_rows_text() {
    let wide = "ab漢字\r\nxy".as_bytes();
    for (output, from, steps, vi, emacs) in [
        (TEXT, at(1, 4), LINE, [0, 11, 0, 0], [0, 10, 0, 0]),
        (TEXT, at(1, 4), DOWN, [0, 20, 7, 0], [0, 20, 6, 0]),
        (TEXT, at(1, 4), UP, [20, 11, 0, 0], [20, 10, 0, 0]),
        (TEXT, at(2, 4), TWO_UP, [20, 20, 7, 0], [20, 20, 6, 0]),
        (WRAPPED, at(1, 4), LINE, [20, 10, 0, 0], [20, 9, 0, 0]),
        (WRAPPED, at(1, 4), DOWN, [20, 20, 7, 0], [20, 20, 6, 0]),
        (BLANK, at(1, 0), LINE, [0, 1, 0, 0], [0, 1, 0, 0]),
        (BLANK, at(0, 2), DOWN, [20, 1, 0, 0], [20, 1, 0, 0]),
        (BLANK, at(1, 0), UP, [20, 1, 0, 0], [20, 1, 0, 0]),
        (BLANK, at(0, 2), TWO_DOWN, [20, 20, 6, 0], [20, 20, 5, 0]),
        (BLANK, at(1, 0), DOWN, [0, 20, 6, 0], [0, 20, 5, 0]),
        (
            b"abcdefghijklmnopqrst",
            at(0, 4),
            LINE,
            [20, 0, 0, 0],
            [20, 0, 0, 0],
        ),
        (b"abc   \r\nxy", at(0, 1), LINE, [4, 0, 0, 0], [3, 0, 0, 0]),
        (wide, at(0, 1), LINE, [7, 0, 0, 0], [6, 0, 0, 0]),
    ] {
        for (keys, widths) in [(Vi, vi), (Emacs, emacs)] {
            let c = copy_after(output, keys, from, steps);
            let text = String::from_utf8_lossy(output);
            let case = format!("{keys:?}, {text:?}, {from:?}, {steps:?}");
            assert_widths(&c, 20, keys, &widths, &case);
        }
    }
}

#[test]
fn selected_lines_with_the_rectangle_setting_on_are_highlighted_as_a_rectangle() {
    let right_half = "ab漢字cd\r\nxyz".as_bytes();
    let left_half = "abc漢字cd\r\nxyz".as_bytes();
    for (keys, copied) in [(Vi, "klmnopqrst\nuvwxyz\n"), (Emacs, "klmnopqrst\nuvwxyz")] {
        for (output, from, steps, widths) in [
            (TEXT, at(1, 4), RECT, [0, 11, 0, 0]),
            (TEXT, at(1, 4), RECT_DOWN, [0, 7, 7, 0]),
            (TEXT, at(1, 4), RECT_UP, [11, 11, 0, 0]),
            (WRAPPED, at(1, 4), RECT, [10, 10, 0, 0]),
            (WRAPPED, at(1, 4), RECT_DOWN, [7, 7, 7, 0]),
            (BLANK, at(1, 0), RECT, [0, 1, 0, 0]),
            (BLANK, at(0, 2), RECT_DOWN, [1, 1, 0, 0]),
            (right_half, at(0, 0), RECT_DOWN, [4, 4, 0, 0]),
            (left_half, at(0, 0), RECT_DOWN, [5, 4, 0, 0]),
        ] {
            let c = copy_after(output, keys, from, steps);
            let text = String::from_utf8_lossy(output);
            let case = format!("{keys:?}, {text:?}, {from:?}, {steps:?}");
            assert_widths(&c, 20, keys, &widths, &case);
        }
        let c = copy_after(TEXT, keys, at(1, 4), RECT_DOWN);
        assert_eq!(c.selection_text(keys, usize::MAX), copied, "{keys:?}");
    }
}

#[test]
fn the_highlight_of_selected_lines_is_cut_to_the_pane() {
    for (cols, vi, emacs) in [
        (5, &[5, 5, 5, 0][..], &[5, 5, 5, 0][..]),
        (30, &[30, 30, 7, 0], &[30, 30, 6, 0]),
        (20, &[20, 20], &[20, 20]),
    ] {
        for (keys, widths) in [(Vi, vi), (Emacs, emacs)] {
            let c = copy_after(TEXT, keys, at(0, 4), TWO_DOWN);
            assert_widths(&c, cols, keys, widths, &format!("{keys:?}, {cols}"));
        }
    }
}

#[test]
fn a_drag_takes_hold_of_selected_lines_where_they_are_highlighted_and_at_their_end() {
    for keys in KEYS {
        for (steps, end) in [(DOWN, at(2, 6)), (UP, at(1, 10)), (RECT_DOWN, at(2, 6))] {
            let c = copy_after(TEXT, keys, at(1, 4), steps);
            let rows = painted(&c, Size::new(20, 4), keys);
            for (line, row) in rows.iter().enumerate() {
                for col in 0..20 {
                    let press = at(line, col);
                    let holds = row.contains(&usize::from(col)) || press == end;
                    let same = holds_at(&c, keys, press);
                    assert_eq!(same, holds, "{keys:?}, {steps:?}, {press:?}");
                }
            }
        }
        let wide = "abc漢字cd\r\nxyz".as_bytes();
        let c = copy_after(wide, keys, at(0, 0), RECT_DOWN);
        assert!(holds_at(&c, keys, at(0, 3)), "{keys:?}");
        assert!(!holds_at(&c, keys, at(0, 4)), "{keys:?}, a right half");
    }
}
