//! The rows of the live screen.

use std::sync::Arc;

use flummux_protocol::{Cell, CellWidth, Color};

use crate::cell::{blank_with_bg, clear_wide};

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

    /// Blanks each half of a wide character whose other half is gone, as an
    /// erase, insert or delete over half of one leaves it. Returns how many
    /// cells it blanked.
    pub(crate) fn blank_orphans(&mut self) -> usize {
        let mut blanked = 0;
        for col in 0..self.cells.len() {
            let width = |c: usize| self.cells.get(c).map(|cell| cell.width);
            let orphan = match width(col) {
                Some(CellWidth::Wide) => width(col + 1) != Some(CellWidth::WideSpacer),
                Some(CellWidth::WideSpacer) => col == 0 || width(col - 1) != Some(CellWidth::Wide),
                _ => false,
            };
            if orphan {
                self.cells[col] = Cell::default();
                blanked += 1;
            }
        }
        blanked
    }

    /// Truncates or pads the row to `cols` cells. A wide character whose
    /// spacer is cut off is blanked.
    fn set_cols(&mut self, cols: u16) {
        let cols = usize::from(cols);
        self.cells.resize(cols, Cell::default());
        if let Some(last) = self.cells.last_mut()
            && last.width == CellWidth::Wide
        {
            clear_wide(last);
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
        self.scroll(top, bottom, lines, blank, true);
    }

    /// Moves rows `top..bottom` down by `lines`, dropping the bottom ones and
    /// filling the top with rows of `blank`.
    pub(crate) fn scroll_down(&mut self, top: u16, bottom: u16, lines: u16, blank: &Cell) {
        self.scroll(top, bottom, lines, blank, false);
    }

    /// Moves rows `top..bottom` by up to the region's height, up or down,
    /// filling the rows left behind with rows of `blank`.
    fn scroll(&mut self, top: u16, bottom: u16, lines: u16, blank: &Cell, up: bool) {
        let (top, bottom) = (usize::from(top), usize::from(bottom).min(self.rows.len()));
        if top >= bottom {
            return;
        }
        let lines = usize::from(lines).min(bottom - top);
        let region = &mut self.rows[top..bottom];
        let vacated = if up {
            region.rotate_left(lines);
            bottom - lines..bottom
        } else {
            region.rotate_right(lines);
            top..top + lines
        };
        let fresh = Arc::new(Row::filled(self.cols, blank));
        for row in &mut self.rows[vacated] {
            *row = Arc::clone(&fresh);
        }
    }

    /// Blanks every row with background `bg`. Returns the cells it wrote.
    pub(crate) fn clear(&mut self, bg: Color) -> usize {
        let fresh = Arc::new(Row::filled(self.cols, &blank_with_bg(bg)));
        for row in &mut self.rows {
            *row = Arc::clone(&fresh);
        }
        self.rows.len() * usize::from(self.cols)
    }

    /// Replaces row `row` with a row of `blank`.
    pub(crate) fn reset_row(&mut self, row: u16, blank: &Cell) {
        if let Some(slot) = self.rows.get_mut(usize::from(row)) {
            *slot = Arc::new(Row::filled(self.cols, blank));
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
