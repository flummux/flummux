//! Per-client frame composition and cell diffing.
//!
//! A client sees one pane drawn at the origin of its terminal. The server keeps
//! the last [`Grid`] it sent to each client and ships only what changed.

use flummux_protocol::{Cell, CellRun, CellWidth, FrameUpdate, Size};

use crate::screen::Snapshot;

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

/// Draws `pane` at the origin of a `client`-sized grid.
///
/// Cells outside the pane are blank and pane cells beyond the client are
/// clipped. The cursor is hidden when it falls outside the client.
pub(crate) fn compose(client: Size, pane: &Snapshot) -> Grid {
    let cols = usize::from(client.cols);
    let rows = usize::from(client.rows);
    let pane_cols = usize::from(pane.size.cols);
    let pane_rows = usize::from(pane.size.rows);
    let mut cells = vec![Cell::blank(); client.area()];
    for row in 0..rows.min(pane_rows) {
        let copied = cols.min(pane_cols);
        let src = &pane.cells[row * pane_cols..row * pane_cols + copied];
        let dst = &mut cells[row * cols..row * cols + copied];
        dst.clone_from_slice(src);
        // Clipping can strand a `Wide` without its spacer; the protocol
        // requires them together, so blank it as the snapshot code does.
        if copied > 0 && copied < pane_cols && dst[copied - 1].width == CellWidth::Wide {
            dst[copied - 1] = Cell::blank();
        }
    }
    let mut cursor = pane.cursor;
    if cursor.col >= client.cols || cursor.row >= client.rows {
        cursor.visible = false;
    }
    Grid {
        size: client,
        cells,
        cursor,
        modes: pane.modes,
    }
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
    use flummux_protocol::{Cursor, TermModes};

    /// Builds a grid of blanks with text written from the start of each row.
    fn grid(size: Size, rows: &[&str]) -> Grid {
        let mut g = compose(size, &snapshot(size, rows));
        g.cursor.visible = true;
        g
    }

    /// Builds a snapshot of blanks with text written from the start of each row.
    fn snapshot(size: Size, rows: &[&str]) -> Snapshot {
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

    fn at(g: &Grid, row: u16, col: u16) -> &Cell {
        &g.cells[index(g, row, col)]
    }

    fn set(g: &mut Grid, row: u16, col: u16, ch: char) {
        let i = index(g, row, col);
        g.cells[i].ch = ch;
    }

    fn text(g: &Grid, row: u16) -> String {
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

    #[test]
    fn compose_pads_outside_the_pane() {
        let pane = snapshot(Size::new(4, 2), &["ab"]);
        let g = compose(Size::new(6, 3), &pane);
        assert_eq!(text(&g, 0), "ab    ");
        assert_eq!(*at(&g, 0, 4), Cell::blank());
        assert_eq!(*at(&g, 0, 5), Cell::blank());
        assert!((0..6).all(|c| *at(&g, 2, c) == Cell::blank()));
    }

    #[test]
    fn compose_hides_cursor_outside_client() {
        let mut pane = snapshot(Size::new(8, 4), &[]);
        pane.cursor = Cursor {
            row: 1,
            col: 6,
            visible: true,
        };
        assert!(!compose(Size::new(4, 4), &pane).cursor.visible);
        assert!(compose(Size::new(8, 4), &pane).cursor.visible);
    }

    #[test]
    fn compose_never_leaves_a_dangling_wide_when_cropping() {
        let mut pane = snapshot(Size::new(4, 1), &[]);
        pane.cells[1].width = CellWidth::Wide;
        pane.cells[2].width = CellWidth::WideSpacer;
        let g = compose(Size::new(2, 1), &pane);
        assert_eq!(*at(&g, 0, 1), Cell::blank());
    }

    #[test]
    fn compose_and_diff_survive_every_small_size() {
        for (pc, pr, cc, cr) in sizes() {
            let pane = snapshot(Size::new(pc, pr), &["xyz"]);
            let g = compose(Size::new(cc, cr), &pane);
            assert_eq!(g.cells.len(), g.size.area());
            let _ = diff(Some(&g), &g);
            let _ = diff(None, &g);
        }
        // `Size::new` clamps, but wire data is deserialised unclamped, so
        // composing into a zero-width client must still not panic.
        let pane = snapshot(Size::new(3, 2), &["xyz"]);
        for rows in 0..=3 {
            let g = compose(Size { cols: 0, rows }, &pane);
            assert_eq!(g.cells.len(), 0);
        }
    }

    fn sizes() -> impl Iterator<Item = (u16, u16, u16, u16)> {
        let r = 1..=4u16;
        r.clone().flat_map(move |a| {
            let r = r.clone();
            r.clone().flat_map(move |b| {
                let r = r.clone();
                r.clone()
                    .flat_map(move |c| r.clone().map(move |d| (a, b, c, d)))
            })
        })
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
