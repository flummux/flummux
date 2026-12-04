//! The rows of the live screen, and the history above it.

use std::collections::VecDeque;
use std::mem;
use std::sync::Arc;

use flummux_protocol::{Attrs, Cell, CellWidth, Color};

use crate::cell::blank_with_bg;

/// One screen row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    /// The row's cells, one per column.
    pub(crate) cells: Vec<Cell>,
    /// Whether printing ran off the end of this row onto the next.
    pub(crate) wrapped: bool,
    /// Whether the last cell is only padding, left because the wide
    /// character that starts the next row did not fit there. Reflow drops
    /// it when the rows join again.
    pub(crate) leading_spacer: bool,
}

impl Row {
    fn filled(cols: u16, blank: &Cell) -> Row {
        Row {
            cells: vec![blank.clone(); usize::from(cols)],
            wrapped: false,
            leading_spacer: false,
        }
    }

    /// A row of `cells` that does not wrap.
    pub(crate) fn of(cells: Vec<Cell>) -> Row {
        Row {
            cells,
            wrapped: false,
            leading_spacer: false,
        }
    }

    /// Ends the row here: it no longer wraps onto the next, and its last
    /// cell is no longer padding.
    pub(crate) fn unwrap(&mut self) {
        self.wrapped = false;
        self.leading_spacer = false;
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

    /// Whether the row shows nothing: it does not wrap, and every cell is a
    /// space or tab with no marks, in the default colours, with no
    /// attribute that draws on a blank. Bold, dim, italic and hidden do
    /// not.
    fn is_blank(&self) -> bool {
        !self.wrapped && !self.leading_spacer && self.cells.iter().all(shows_nothing)
    }
}

/// Whether `cell` shows nothing: a space or tab with no marks, in the
/// default colours, with no attribute that draws on a blank. Bold, dim,
/// italic and hidden do not.
pub(crate) fn shows_nothing(cell: &Cell) -> bool {
    let drawn = [Attrs::REVERSE, Attrs::UNDERLINE, Attrs::STRIKE];
    matches!(cell.ch, ' ' | '\t')
        && cell.zerowidth.is_empty()
        && cell.width == CellWidth::Normal
        && cell.fg == Color::Default
        && cell.bg == Color::Default
        && !drawn.iter().any(|&attr| cell.attrs.contains(attr))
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

    /// Moves rows `top..bottom` up by `lines`, filling the bottom with rows
    /// of `blank`. The rows moved off the top are handed to `gone`, top
    /// first.
    pub(crate) fn scroll_up(
        &mut self,
        top: u16,
        bottom: u16,
        lines: u16,
        blank: &Cell,
        gone: impl FnMut(Arc<Row>),
    ) {
        self.scroll(top, bottom, lines, blank, true, gone);
    }

    /// Moves rows `top..bottom` down by `lines`, dropping the bottom ones and
    /// filling the top with rows of `blank`.
    pub(crate) fn scroll_down(&mut self, top: u16, bottom: u16, lines: u16, blank: &Cell) {
        self.scroll(top, bottom, lines, blank, false, drop);
    }

    /// Moves rows `top..bottom` by up to the region's height, up or down,
    /// handing the rows moved out to `gone` in order and filling the rows
    /// left behind with rows of `blank`.
    fn scroll(
        &mut self,
        top: u16,
        bottom: u16,
        lines: u16,
        blank: &Cell,
        up: bool,
        mut gone: impl FnMut(Arc<Row>),
    ) {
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
            gone(mem::replace(row, Arc::clone(&fresh)));
        }
    }

    /// How many rows there are from the top down to the last one that is
    /// not blank, or 0 if every row is.
    pub(crate) fn rows_in_use(&self) -> u16 {
        let last = self.rows.iter().rposition(|row| !row.is_blank());
        last.map_or(0, |row| u16::try_from(row + 1).unwrap_or(u16::MAX))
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

    /// Takes every row out, top first, leaving the screen empty.
    pub(crate) fn take_rows(&mut self) -> Vec<Row> {
        mem::take(&mut self.rows)
            .into_iter()
            .map(Arc::unwrap_or_clone)
            .collect()
    }

    /// Makes `rows`, top first, the screen's rows, each `cols` cells long.
    pub(crate) fn set_rows(&mut self, rows: Vec<Row>, cols: u16) {
        self.rows = rows.into_iter().map(Arc::new).collect();
        self.cols = cols;
    }
}

/// The lines that scrolled off the top of the primary screen, oldest
/// first, and how far back the view is into them.
#[derive(Debug, Clone)]
pub(crate) struct History {
    pub(crate) rows: VecDeque<Row>,
    limit: usize,
    /// Lines of history the view shows above the live screen.
    offset: usize,
}

impl History {
    /// An empty history keeping at most `limit` lines.
    pub(crate) fn new(limit: usize) -> History {
        History {
            rows: VecDeque::new(),
            limit,
            offset: 0,
        }
    }

    /// Lines held.
    pub(crate) fn len(&self) -> usize {
        self.rows.len()
    }

    /// Lines of history the view shows above the live screen.
    pub(crate) fn offset(&self) -> usize {
        self.offset
    }

    /// The most lines it keeps.
    pub(crate) fn limit(&self) -> usize {
        self.limit
    }

    /// Puts the view `offset` lines back, but no further than the oldest
    /// line.
    pub(crate) fn set_offset(&mut self, offset: usize) {
        self.offset = offset.min(self.rows.len());
    }

    /// Adds `row` as the newest line, dropping the oldest past the limit.
    /// A view that is back moves one line further back, so it keeps
    /// showing the same lines until it reaches the oldest one.
    pub(crate) fn push(&mut self, row: Arc<Row>) {
        if self.limit == 0 {
            return;
        }
        if self.rows.len() == self.limit {
            self.rows.pop_front();
        }
        self.rows.push_back(Arc::unwrap_or_clone(row));
        if self.offset > 0 {
            self.offset = (self.offset + 1).min(self.rows.len());
        }
    }

    /// Moves the view `lines` back, or forward when negative, stopping at
    /// the oldest line and at the live screen.
    pub(crate) fn scroll(&mut self, lines: i32) {
        let len = i64::try_from(self.rows.len()).unwrap_or(i64::MAX);
        let offset = i64::try_from(self.offset).unwrap_or(i64::MAX);
        let moved = offset.saturating_add(i64::from(lines)).clamp(0, len);
        self.offset = usize::try_from(moved).unwrap_or(0);
    }

    /// Returns the view to the live screen.
    pub(crate) fn reset_view(&mut self) {
        self.offset = 0;
    }

    /// Drops every line and returns the view to the live screen.
    pub(crate) fn clear(&mut self) {
        self.rows.clear();
        self.offset = 0;
    }

    /// The line on row `row` of the view, if that row shows history.
    pub(crate) fn view_row(&self, row: u16) -> Option<&Row> {
        let row = usize::from(row);
        let above = self.offset.checked_sub(row + 1)?;
        self.rows.get(self.rows.len() - 1 - above)
    }
}

#[cfg(test)]
mod tests;
