//! The rows of the live screen.

use std::sync::Arc;

use crate::cell::{Cell, Width};

/// One screen row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    /// The row's cells, one per column.
    pub(crate) cells: Vec<Cell>,
    /// Whether printing ran off the end of this row onto the next.
    pub(crate) wrapped: bool,
}

impl Row {
    fn filled(cols: u16, blank: &Cell) -> Row {
        Row {
            cells: vec![blank.clone(); usize::from(cols)],
            wrapped: false,
        }
    }

    /// Truncates or pads the row to `cols` cells. A wide character whose
    /// spacer is cut off is blanked.
    fn set_cols(&mut self, cols: u16) {
        let cols = usize::from(cols);
        self.cells.resize(cols, Cell::default());
        if let Some(last) = self.cells.last_mut()
            && last.width == Width::Wide
        {
            last.clear_wide();
        }
    }
}

/// The live screen. Rows are shared so a copy of the screen costs a pointer
/// per row; every write goes through [`Grid::row_mut`], which copies a row
/// only while a copy of it is held elsewhere.
#[derive(Debug, Clone)]
pub(crate) struct Grid {
    rows: Vec<Arc<Row>>,
    cols: u16,
}

impl Grid {
    /// A blank screen of `cols` x `rows`.
    pub(crate) fn new(cols: u16, rows: u16) -> Grid {
        let blank = Arc::new(Row::filled(cols, &Cell::default()));
        Grid {
            rows: vec![blank; usize::from(rows)],
            cols,
        }
    }

    /// Columns per row.
    pub(crate) fn cols(&self) -> u16 {
        self.cols
    }

    /// Number of rows.
    pub(crate) fn rows(&self) -> u16 {
        u16::try_from(self.rows.len()).unwrap_or(u16::MAX)
    }

    /// Row `row`, if it is on the screen.
    pub(crate) fn row(&self, row: u16) -> Option<&Row> {
        self.rows.get(usize::from(row)).map(Arc::as_ref)
    }

    /// Row `row` for writing, if it is on the screen.
    pub(crate) fn row_mut(&mut self, row: u16) -> Option<&mut Row> {
        self.rows.get_mut(usize::from(row)).map(Arc::make_mut)
    }

    /// Cell (`row`, `col`), if it is on the screen.
    pub(crate) fn cell(&self, row: u16, col: u16) -> Option<&Cell> {
        self.row(row)?.cells.get(usize::from(col))
    }

    /// Cell (`row`, `col`) for writing, if it is on the screen.
    pub(crate) fn cell_mut(&mut self, row: u16, col: u16) -> Option<&mut Cell> {
        self.row_mut(row)?.cells.get_mut(usize::from(col))
    }

    /// Moves rows `top..bottom` up by `lines`, dropping the top ones and
    /// filling the bottom with rows of `blank`.
    pub(crate) fn scroll_up(&mut self, top: u16, bottom: u16, lines: u16, blank: &Cell) {
        let (top, bottom) = (usize::from(top), usize::from(bottom).min(self.rows.len()));
        if top >= bottom {
            return;
        }
        let lines = usize::from(lines).min(bottom - top);
        self.rows[top..bottom].rotate_left(lines);
        let fresh = Arc::new(Row::filled(self.cols, blank));
        for row in &mut self.rows[bottom - lines..bottom] {
            *row = Arc::clone(&fresh);
        }
    }

    /// Truncates or pads the screen to `cols` x `rows`, keeping the top
    /// left corner.
    pub(crate) fn resize(&mut self, cols: u16, rows: u16) {
        if cols != self.cols {
            for row in &mut self.rows {
                Arc::make_mut(row).set_cols(cols);
            }
            self.cols = cols;
        }
        let blank = Arc::new(Row::filled(cols, &Cell::default()));
        self.rows.resize(usize::from(rows), blank);
    }
}

#[cfg(test)]
mod tests;
