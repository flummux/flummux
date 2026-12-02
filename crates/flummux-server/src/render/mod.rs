//! Per-client frame composition and cell diffing.
//!
//! A client sees its session's window: panes joined by borders, composed into
//! one [`Grid`]. The server keeps the last grid it sent to each client and
//! ships only what changed.

mod compose;
mod highlight;

use flummux_protocol::{Cell, CellRun, CellWidth, FrameUpdate};

use crate::screen::Snapshot;

pub(crate) use compose::{PaneView, View, compose};
#[cfg(test)]
pub(crate) use highlight::BorderStyle;
pub(crate) use highlight::{PULSE_TICKS, PulseOptions, border_style};

/// A client-sized picture of what that client's terminal should show.
///
/// It has the same shape as a pane [`Snapshot`], so it is an alias rather than
/// a second copy of the struct.
pub(crate) type Grid = Snapshot;

/// The cells of one row of `grid`.
fn row_of(grid: &Grid, row: usize) -> &[Cell] {
    let cols = usize::from(grid.size.cols);
    &grid.cells[row * cols..(row + 1) * cols]
}

/// Describes how to get from `prev` to `next`.
///
/// Sends everything when there is no previous grid or the size changed;
/// otherwise one run per maximal span of changed cells per row. Spans are
/// widened so a `Wide` cell and its `WideSpacer` always travel together.
pub(crate) fn diff(prev: Option<&Grid>, next: &Grid) -> FrameUpdate {
    let prev = prev.filter(|p| p.size == next.size);
    let mut runs = Vec::new();
    for row in 0..usize::from(next.size.rows) {
        let new_row = row_of(next, row);
        match prev {
            None => runs.push(run(row, 0, new_row)),
            Some(p) => changed_runs(row, row_of(p, row), new_row, &mut runs),
        }
    }
    FrameUpdate {
        size: next.size,
        full: prev.is_none(),
        runs,
        cursor: next.cursor,
        modes: next.modes,
    }
}

/// Marks the partner of every dirty half of a wide character dirty too, so
/// a `Wide` cell and its `WideSpacer` are always sent together.
fn pair_wide_halves(row: &[Cell], dirty: &mut [bool]) {
    // Reading from a copy keeps the result independent of the scan order.
    let changed = dirty.to_vec();
    for (col, cell) in row.iter().enumerate() {
        if !changed[col] {
            continue;
        }
        match cell.width {
            CellWidth::Wide => {
                if let Some(d) = dirty.get_mut(col + 1) {
                    *d = true;
                }
            }
            CellWidth::WideSpacer => {
                if let Some(d) = col.checked_sub(1).and_then(|c| dirty.get_mut(c)) {
                    *d = true;
                }
            }
            CellWidth::Normal => {}
        }
    }
}

/// Builds a run from `cells` starting at `col`.
fn run(row: usize, col: usize, cells: &[Cell]) -> CellRun {
    CellRun {
        // Indices come from a grid whose dimensions fit in `u16`.
        row: u16::try_from(row).unwrap_or(u16::MAX),
        col: u16::try_from(col).unwrap_or(u16::MAX),
        cells: cells.to_vec(),
    }
}

/// Appends one run per maximal changed span of a row.
fn changed_runs(row: usize, old: &[Cell], new: &[Cell], runs: &mut Vec<CellRun>) {
    let mut dirty: Vec<bool> = old.iter().zip(new).map(|(a, b)| a != b).collect();
    pair_wide_halves(new, &mut dirty);
    let mut col = 0;
    while col < dirty.len() {
        if !dirty[col] {
            col += 1;
            continue;
        }
        let start = col;
        while col < dirty.len() && dirty[col] {
            col += 1;
        }
        runs.push(run(row, start, &new[start..col]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flummux_protocol::{Cursor, Size, TermModes};

    /// Builds a grid of blanks with text written from the start of each row.
    fn grid(size: Size, rows: &[&str]) -> Grid {
        let mut g = compose(size, &View::single(snapshot(size, rows)));
        g.cursor.visible = true;
        g
    }

    /// Builds a snapshot of blanks with text written from the start of each row.
    pub(super) fn snapshot(size: Size, rows: &[&str]) -> Snapshot {
        let mut cells = vec![Cell::blank(); size.area()];
        let cols = usize::from(size.cols);
        for (r, text) in rows.iter().enumerate().take(usize::from(size.rows)) {
            for (c, ch) in text.chars().enumerate().take(cols) {
                cells[r * cols + c].ch = ch;
            }
        }
        Snapshot {
            size,
            cells,
            cursor: Cursor {
                row: 0,
                col: 0,
                visible: true,
            },
            modes: TermModes::default(),
        }
    }

    fn index(g: &Grid, row: u16, col: u16) -> usize {
        usize::from(row) * usize::from(g.size.cols) + usize::from(col)
    }

    pub(super) fn at(g: &Grid, row: u16, col: u16) -> &Cell {
        &g.cells[index(g, row, col)]
    }

    fn set(g: &mut Grid, row: u16, col: u16, ch: char) {
        let i = index(g, row, col);
        g.cells[i].ch = ch;
    }

    pub(super) fn text(g: &Grid, row: u16) -> String {
        (0..g.size.cols).map(|c| at(g, row, c).ch).collect()
    }

    /// A grid with a wide character at (0, 2) and its spacer at (0, 3).
    fn wide_grid() -> Grid {
        let mut g = grid(Size::new(6, 1), &["ab"]);
        g.cells[2].ch = '世';
        g.cells[2].width = CellWidth::Wide;
        g.cells[3].width = CellWidth::WideSpacer;
        g
    }

    /// Asserts `u` holds exactly the runs `(row, col, len)`, in order, and that
    /// each carries the cells of the same span of the NEW grid `new`.
    fn assert_runs(u: &FrameUpdate, new: &Grid, expected: &[(u16, u16, usize)]) {
        let got: Vec<_> = u
            .runs
            .iter()
            .map(|r| (r.row, r.col, r.cells.len()))
            .collect();
        assert_eq!(got, expected);
        for r in &u.runs {
            let start = index(new, r.row, r.col);
            assert_eq!(r.cells, new.cells[start..start + r.cells.len()]);
        }
    }

    /// Changes only the foreground colour of one cell.
    fn recolour(g: &mut Grid, row: u16, col: u16) {
        let i = index(g, row, col);
        g.cells[i].fg = flummux_protocol::Color::Indexed(1);
    }

    /// Writes a wide character at `col` and its spacer after it.
    fn put_wide(g: &mut Grid, row: u16, col: u16) {
        let i = index(g, row, col);
        g.cells[i].ch = '世';
        g.cells[i].width = CellWidth::Wide;
        g.cells[i + 1].width = CellWidth::WideSpacer;
    }

    #[test]
    fn first_frame_is_full() {
        let mut g = grid(Size::new(5, 3), &["hi", "", "yo"]);
        g.modes.bracketed_paste = true;
        let u = diff(None, &g);
        assert!(u.full);
        assert_runs(&u, &g, &[(0, 0, 5), (1, 0, 5), (2, 0, 5)]);
        assert_eq!((u.cursor, u.modes), (g.cursor, g.modes));
    }

    #[test]
    fn size_change_forces_full() {
        let a = grid(Size::new(5, 3), &[]);
        let b = grid(Size::new(6, 3), &[]);
        assert!(diff(Some(&a), &b).full);
    }

    #[test]
    fn identical_grids_send_no_runs() {
        let a = grid(Size::new(5, 3), &["hi"]);
        let mut b = a.clone();
        let u = diff(Some(&a), &b);
        assert!(!u.full);
        assert_runs(&u, &b, &[]);
        assert_eq!(u.cursor, a.cursor);
        // Cursor and modes ride along even when no cell changed.
        b.cursor = Cursor {
            row: 2,
            col: 3,
            visible: false,
        };
        b.modes.app_cursor = true;
        let u = diff(Some(&a), &b);
        assert_runs(&u, &b, &[]);
        assert_eq!((u.cursor, u.modes), (b.cursor, b.modes));
    }

    #[test]
    fn changed_span_is_one_run() {
        let a = grid(Size::new(8, 3), &[]);
        let mut b = a.clone();
        for c in 2..5 {
            set(&mut b, 1, c, 'x');
        }
        assert_runs(&diff(Some(&a), &b), &b, &[(1, 2, 3)]);
    }

    #[test]
    fn separate_changes_are_separate_runs() {
        let a = grid(Size::new(8, 1), &[]);
        let mut b = a.clone();
        set(&mut b, 0, 1, 'x');
        set(&mut b, 0, 7, 'y');
        assert_runs(&diff(Some(&a), &b), &b, &[(0, 1, 1), (0, 7, 1)]);
    }

    #[test]
    fn diff_never_splits_wide_char() {
        let a = wide_grid();
        // Only the spacer changes, then only the wide cell.
        for col in [3, 2] {
            let mut b = a.clone();
            recolour(&mut b, 0, col);
            assert_runs(&diff(Some(&a), &b), &b, &[(0, 2, 2)]);
        }
    }

    #[test]
    fn widened_run_merges_with_an_abutting_change() {
        let a = wide_grid();
        let mut b = a.clone();
        set(&mut b, 0, 1, 'x');
        recolour(&mut b, 0, 3);
        // Cell 1 changed itself, 2 is pulled in by the spacer: one run.
        assert_runs(&diff(Some(&a), &b), &b, &[(0, 1, 3)]);
    }

    #[test]
    fn new_wide_over_normal_cells_is_sent_whole() {
        let a = grid(Size::new(6, 1), &["abcdef"]);
        let mut b = a.clone();
        put_wide(&mut b, 0, 2);
        assert_runs(&diff(Some(&a), &b), &b, &[(0, 2, 2)]);
    }

    #[test]
    fn wide_pair_at_the_last_columns_is_sent_whole() {
        // A spacer in column 0 is unreachable: snapshots put every spacer
        // after its Wide and `compose` only crops on the right.
        let mut a = grid(Size::new(6, 1), &[]);
        put_wide(&mut a, 0, 4);
        let mut b = a.clone();
        recolour(&mut b, 0, 5);
        assert_runs(&diff(Some(&a), &b), &b, &[(0, 4, 2)]);
        let mut b = a.clone();
        recolour(&mut b, 0, 4);
        assert_runs(&diff(Some(&a), &b), &b, &[(0, 4, 2)]);
    }

    #[test]
    fn widened_span_does_not_leak_across_rows() {
        let mut a = grid(Size::new(6, 2), &[]);
        put_wide(&mut a, 0, 4);
        let mut b = a.clone();
        recolour(&mut b, 0, 5);
        recolour(&mut b, 1, 0);
        assert_runs(&diff(Some(&a), &b), &b, &[(0, 4, 2), (1, 0, 1)]);
    }
}
