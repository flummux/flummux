//! Resizing a screen. Rows change first, then columns.
//!
//! The primary screen and its history change width as one text: rows
//! joined by a wrap are rejoined and split again at the new width, and the
//! cursor stays on the character it was on. The alternate screen is cut or
//! padded instead. Both keep the cursor's row on screen as rows go, pushing
//! lines into history or pulling them back.

use flummux_protocol::{Cell, CellWidth};

use crate::grid::{Grid, History, Row, shows_nothing};
use crate::terminal::{CursorState, Size};

mod columns;

/// One screen and what moves with it when it changes size.
pub(crate) struct Screen<'a> {
    pub(crate) grid: &'a mut Grid,
    pub(crate) cursor: &'a mut CursorState,
    /// The cursor a restore brings back.
    pub(crate) saved: &'a mut CursorState,
    /// The lines above the screen; the alternate screen's is empty and
    /// keeps nothing.
    pub(crate) history: &'a mut History,
    /// Whether rows joined by a wrap are rejoined at the new width.
    pub(crate) reflow: bool,
}

/// Changes `screen` to `size`.
pub(crate) fn resize(screen: &mut Screen<'_>, size: Size) {
    let rows = screen.grid.rows();
    if size.rows > rows {
        grow_rows(
            screen.grid,
            screen.cursor,
            screen.saved,
            screen.history,
            size.rows,
        );
    } else if size.rows < rows {
        shrink_rows(
            screen.grid,
            screen.cursor,
            screen.saved,
            screen.history,
            size.rows,
        );
    }
    if size.cols != screen.grid.cols() {
        columns::resize(screen, size.cols);
    }
}

/// Adds rows at the top from the newest lines of history while there are
/// any, and blank rows at the bottom after that. The cursors move down
/// with the lines above them.
fn grow_rows(
    grid: &mut Grid,
    cursor: &mut CursorState,
    saved: &mut CursorState,
    history: &mut History,
    rows: u16,
) {
    let added = usize::from(rows - grid.rows());
    let pulled = added.min(history.len());
    let mut lines = Vec::with_capacity(usize::from(rows));
    lines.extend(history.rows.drain(history.len() - pulled..));
    lines.extend(grid.take_rows());
    let cols = grid.cols();
    lines.resize_with(usize::from(rows), || blank_row(usize::from(cols)));
    grid.set_rows(lines, cols);
    let pulled = u16::try_from(pulled).unwrap_or(u16::MAX);
    cursor.row += pulled;
    saved.row += pulled;
    history.set_offset(history.offset().saturating_sub(added));
}

/// Removes rows. When the cursor would fall off the bottom, the top rows
/// go into history so it stays on the last row; the rest go from the
/// bottom.
fn shrink_rows(
    grid: &mut Grid,
    cursor: &mut CursorState,
    saved: &mut CursorState,
    history: &mut History,
    rows: u16,
) {
    let lifted = (cursor.row + 1).saturating_sub(rows);
    let mut lines = grid.take_rows().into_iter();
    for row in lines.by_ref().take(usize::from(lifted)) {
        history.push(row.into());
    }
    let kept = lines.take(usize::from(rows)).collect();
    grid.set_rows(kept, grid.cols());
    cursor.row = cursor.row.min(rows - 1);
    saved.row = saved.row.min(rows - 1);
}

/// A row of `cols` default cells.
fn blank_row(cols: usize) -> Row {
    Row::of(vec![Cell::default(); cols])
}

/// A cell during reflow, with the row ends it carries: the end of a row
/// that wraps, or padding for a wide character on the next row.
#[derive(Debug, Clone, Default)]
struct Slot {
    cell: Cell,
    wrap: bool,
    padding: bool,
}

impl Slot {
    /// Whether the cell has content: it shows something, or it ends a
    /// wrapped row, or it is half or padding of a wide character.
    fn is_empty(&self) -> bool {
        !self.wrap && !self.padding && shows_nothing(&self.cell)
    }

    fn is_wide(&self) -> bool {
        self.cell.width == CellWidth::Wide
    }

    /// Padding left in the last column for a wide character that moved to
    /// the next row.
    fn padding() -> Slot {
        Slot {
            padding: true,
            ..Slot::default()
        }
    }
}

/// `row` as slots, its wrap and padding carried by the last one.
fn slots(row: Row) -> Vec<Slot> {
    let mut slots: Vec<Slot> = row
        .cells
        .into_iter()
        .map(|cell| Slot {
            cell,
            ..Slot::default()
        })
        .collect();
    if let Some(last) = slots.last_mut() {
        last.wrap = row.wrapped;
        last.padding = row.leading_spacer;
    }
    slots
}

/// `slots` as a row, wrapping and padded as its last slot says. A wide
/// character left without its spacer is blanked.
fn row(slots: Vec<Slot>) -> Row {
    let (wrapped, leading_spacer) = slots.last().map_or((false, false), |s| (s.wrap, s.padding));
    let mut row = Row::of(slots.into_iter().map(|slot| slot.cell).collect());
    row.wrapped = wrapped;
    row.leading_spacer = leading_spacer;
    row.blank_orphans();
    row
}

#[cfg(test)]
mod tests;
