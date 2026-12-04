use std::sync::Arc;

use super::Grid;
use flummux_protocol::{Cell, Color};

use crate::cell::blank_with_bg;
use crate::testing::rows;
use crate::{Config, Size, Terminal};

fn grid_with_rows(labels: &str) -> Grid {
    let rows = u16::try_from(labels.len()).unwrap();
    let mut grid = Grid::new(2, rows);
    for (row, ch) in (0..rows).zip(labels.chars()) {
        grid.cell_mut(row, 0).unwrap().ch = ch;
    }
    grid
}

fn labels(grid: &Grid) -> String {
    (0..grid.rows())
        .map(|row| grid.cell(row, 0).unwrap().ch)
        .collect()
}

#[test]
fn filled_rows_share_one_row_until_one_is_written() {
    let mut grid = grid_with_rows("abcd");
    let x = Cell {
        ch: 'x',
        ..Cell::default()
    };
    assert_eq!(grid.fill_rows(1..3, &x), 4);
    assert!(Arc::ptr_eq(&grid.rows[1], &grid.rows[2]));
    assert_eq!(labels(&grid), "axxd");
    grid.cell_mut(2, 0).unwrap().ch = 'y';
    assert_eq!(labels(&grid), "axyd");
    assert_eq!(grid.fill_rows(3..9, &x), 2, "rows past the screen are none");
}

#[test]
fn rows_in_use_looks_past_shared_blank_rows() {
    let mut grid = grid_with_rows("ab");
    grid.fill_rows(0..2, &Cell::default());
    assert_eq!(grid.rows_in_use(), 0);
    grid.cell_mut(0, 0).unwrap().ch = 'a';
    assert_eq!(grid.rows_in_use(), 1);
}

#[test]
fn scrolling_a_region_leaves_the_rows_outside_it() {
    let mut grid = grid_with_rows("abcd");
    grid.scroll_up(1, 3, 1, &Cell::default(), drop);
    assert_eq!(labels(&grid), "ac d");
}

#[test]
fn scrolled_in_rows_take_the_blank_given() {
    let mut grid = grid_with_rows("ab");
    grid.scroll_up(0, 2, 5, &blank_with_bg(Color::Indexed(4)), drop);
    assert_eq!(grid.cell(1, 1).unwrap().bg, Color::Indexed(4));
    assert_eq!(labels(&grid), "  ");
}

#[test]
fn a_copy_of_the_screen_is_unchanged_by_writes() {
    let mut grid = grid_with_rows("ab");
    let copy = grid.clone();
    grid.cell_mut(0, 0).unwrap().ch = 'z';
    assert_eq!(labels(&copy), "ab");
    assert_eq!(labels(&grid), "zb");
}

/// A 10 x 3 terminal keeping `history` lines, fed `bytes`.
fn with_history(history: usize, bytes: &[u8]) -> Terminal {
    let mut t = Terminal::new(Size::new(10, 3), Config { history });
    t.feed(bytes);
    t
}

/// Asserts the view is on the live screen, showing `expected`, with
/// `history` lines above it.
fn assert_live(t: &Terminal, history: usize, expected: [&str; 3]) {
    assert_eq!(t.scroll_position(), (0, history));
    assert_eq!(rows(t), expected);
    assert!(t.cursor().visible);
}

/// Lines `a` to `j`, ending with the cursor after `j`.
const TEN: &[u8] = b"a\r\nb\r\nc\r\nd\r\ne\r\nf\r\ng\r\nh\r\ni\r\nj";

#[test]
fn lines_scrolled_off_the_top_go_to_history() {
    let mut t = with_history(100, b"a\r\nb\r\nc\r\nd");
    assert_eq!(t.scroll_position(), (0, 1));
    t.scroll(1);
    assert_eq!(rows(&t), ["a", "b", "c"]);
    assert!(!t.cursor().visible);
    t.reset_scroll();
    assert_live(&t, 1, ["b", "c", "d"]);
}

#[test]
fn history_drops_its_oldest_lines_past_the_limit() {
    let mut t = with_history(2, TEN);
    assert_eq!(t.scroll_position(), (0, 2));
    t.scroll(9);
    assert_eq!(rows(&t), ["f", "g", "h"]);
}

#[test]
fn no_history_is_kept_at_a_limit_of_zero() {
    let mut t = with_history(0, TEN);
    t.scroll(3);
    assert_live(&t, 0, ["h", "i", "j"]);
}

#[test]
fn scrolling_stops_at_the_oldest_line_and_the_live_screen() {
    let mut t = with_history(100, TEN);
    t.scroll(i32::MAX);
    assert_eq!(t.scroll_position(), (7, 7));
    t.scroll(-2);
    assert_eq!(t.scroll_position(), (5, 7));
    t.scroll(i32::MIN);
    assert_eq!(t.scroll_position(), (0, 7));
}

#[test]
fn output_while_scrolled_back_keeps_the_view_on_its_line() {
    let mut t = with_history(100, TEN);
    t.scroll(2);
    let before = rows(&t);
    t.feed(b"\r\nk\r\nl");
    assert_eq!(t.scroll_position(), (4, 9));
    assert_eq!(rows(&t), before);
}

#[test]
fn a_full_history_holds_the_view_at_its_oldest_line() {
    let mut t = with_history(4, TEN);
    t.scroll(3);
    t.feed(b"\r\nk\r\nl");
    assert_eq!(t.scroll_position(), (4, 4));
    assert_eq!(rows(&t), ["f", "g", "h"]);
}

/// X5: the oracle moves the view by the lines a region scrolls once its
/// history is full, though a region with a top margin makes no history.
#[test]
fn a_full_history_with_a_top_margin_region_keeps_the_view() {
    let mut t = with_history(4, TEN);
    t.scroll(2);
    let before = rows(&t);
    t.feed(b"\x1b[2;3r\x1b[3;1H\n\n");
    assert_eq!(t.scroll_position(), (2, 4));
    assert_eq!(rows(&t), before);
}

#[test]
fn a_region_with_a_top_margin_makes_no_history() {
    let t = with_history(100, b"a\r\nb\r\nc\x1b[2;3r\x1b[3;1H\n\n\x1b[2S");
    assert_eq!(t.scroll_position(), (0, 0));
}

#[test]
fn a_region_at_the_top_makes_history_and_keeps_the_rows_below() {
    let mut t = with_history(100, b"a\r\nb\r\nc\x1b[1;2r\x1b[2;1H\n");
    assert_eq!(rows(&t), ["b", "", "c"]);
    t.scroll(1);
    assert_eq!(rows(&t), ["a", "b", ""]);
}

#[test]
fn deleting_lines_from_the_top_row_makes_history() {
    let mut t = with_history(100, b"a\r\nb\r\nc\x1b[H\x1b[2M");
    assert_eq!(t.scroll_position(), (0, 2));
    t.feed(b"\x1b[2;1H\x1b[M");
    assert_eq!(t.scroll_position(), (0, 2));
    t.scroll(2);
    assert_eq!(rows(&t), ["a", "b", "c"]);
}

#[test]
fn scrolling_down_makes_no_history() {
    let t = with_history(100, b"a\r\nb\r\nc\x1b[H\x1bM\x1b[T\x1b[L");
    assert_eq!(t.scroll_position(), (0, 0));
}

#[test]
fn ed_3_clears_history_and_returns_the_view() {
    let mut t = with_history(100, TEN);
    t.scroll(3);
    t.feed(b"\x1b[3J");
    assert_live(&t, 0, ["h", "i", "j"]);
}

#[test]
fn ed_2_moves_the_rows_in_use_into_history() {
    let mut t = with_history(100, b"a\r\nb\x1b[2J");
    assert_live(&t, 2, ["", "", ""]);
    t.scroll(2);
    assert_eq!(rows(&t), ["a", "b", ""]);
}

#[test]
fn ed_2_on_a_blank_screen_with_no_history_makes_one_blank_line() {
    let t = with_history(100, b"\x1b[2J");
    assert_eq!(t.scroll_position(), (0, 1));
    let t = with_history(100, b"\x1b[2J\x1b[2J");
    assert_eq!(t.scroll_position(), (0, 1));
}

#[test]
fn ed_2_counts_styled_blanks_as_text() {
    for (bytes, lines) in [
        (&b"\x1b[3;1H\x1b[4m \x1b[2J"[..], 3),
        (b"\x1b[3;1H\x1b[1;2;3;8m \x1b[2J", 1),
        (b"\x1b[2;1H\x1b[41m \x1b[2J", 2),
        (b"\x1b[2;1H\x1b[32m \x1b[2J", 2),
        (b"\x1b[3;1H\t\x1b[2J", 1),
        ("\x1b[2;1H \u{301}\x1b[2J".as_bytes(), 2),
        (b"          a\x1b[2;1H\x1b[2K\x1b[2J", 1),
    ] {
        let t = with_history(100, bytes);
        assert_eq!(t.scroll_position(), (0, lines), "{bytes:?}");
    }
}

#[test]
fn the_alternate_screen_makes_no_history_and_hides_the_view() {
    let mut t = with_history(100, TEN);
    t.scroll(3);
    t.feed(b"\x1b[?1049h");
    assert_eq!(t.scroll_position(), (0, 0));
    assert!(t.cursor().visible);
    t.feed(b"x\r\ny\r\nz\r\n\x1b[2J\x1b[3J");
    t.scroll(1);
    t.reset_scroll();
    assert_eq!(t.scroll_position(), (0, 0));
    t.feed(b"\x1b[?1049l");
    assert_eq!(t.scroll_position(), (3, 7));
}

#[test]
fn reset_clears_history() {
    let mut t = with_history(100, TEN);
    t.scroll(3);
    t.feed(b"\x1bc");
    assert_eq!(t.scroll_position(), (0, 0));
}

#[test]
fn a_row_past_the_bottom_of_a_scrolled_view_is_empty() {
    let mut t = with_history(100, TEN);
    t.scroll(2);
    assert_eq!(t.view_row(3).len(), 0);
}
