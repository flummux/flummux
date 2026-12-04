use super::Grid;
use flummux_protocol::{Cell, Color};

use crate::cell::blank_with_bg;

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
fn scrolling_a_region_leaves_the_rows_outside_it() {
    let mut grid = grid_with_rows("abcd");
    grid.scroll_up(1, 3, 1, &Cell::default());
    assert_eq!(labels(&grid), "ac d");
}

#[test]
fn scrolled_in_rows_take_the_blank_given() {
    let mut grid = grid_with_rows("ab");
    grid.scroll_up(0, 2, 5, &blank_with_bg(Color::Indexed(4)));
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
