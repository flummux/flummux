//! Resizing a screen. Rows change first, then columns.
//!
//! The primary screen and its history change width as one text: rows
//! joined by a wrap are rejoined and split again at the new width, and the
//! cursor stays on the character it was on: a line it rejoins in history
//! comes back onto the screen with it (X27). Rows that narrowing adds take
//! the blank rows under the cursor before text that was on the screen at the
//! wider width goes into history, where alacritty pushes lines into history
//! first (X46). Widening gives those blank rows back before it fills the
//! screen from history (X52). Where no blank row is left, rows with text go
//! from the bottom rather than text of the cursor's own line that was on that
//! wider screen into history (X53). A view scrolled back keeps the line at
//! its top as far as the history allows (X26). The saved cursor goes with
//! its character too, or to the top left when that left the screen, and
//! never changes where lines go (X50). The alternate screen is cut or
//! padded instead: its saved
//! cursor keeps its row and stops at the last column. Widening it moves a
//! cursor waiting to wrap to the column after the character it is on, as
//! reflow does (X30), unless a wide character widened from one column fills
//! the row (X2). Narrowing it past the cursor leaves the cursor waiting to
//! wrap in the last column. A cursor that printed there with wrap mode off
//! is on its character, not after it, and stays on it.
//! Both keep the cursor's row on screen as rows go, pushing lines into
//! history or pulling them back. Only lines that left the screen after it
//! was last cleared, by ED 2, a reset or ED 0 from the top left (X41), come
//! back; where there are too few, blank rows at the bottom fill the screen
//! (X39).

use flummux_protocol::{Cell, CellWidth};

use crate::grid::{End, Grid, History, Row, shows_nothing};
use crate::terminal::{CursorState, Size};

mod columns;

/// One screen and what moves with it when it changes size.
pub(crate) struct Screen<'a> {
    pub(crate) grid: &'a mut Grid,
    pub(crate) cursor: &'a mut CursorState,
    /// The cursor a restore brings back, or `None` when nothing was saved.
    pub(crate) saved: &'a mut Option<CursorState>,
    /// The lines above the screen; the alternate screen's is empty and
    /// keeps nothing.
    pub(crate) history: &'a mut History,
    /// Whether rows joined by a wrap are rejoined at the new width.
    pub(crate) reflow: bool,
}

/// Changes `screen` to `size`.
pub(crate) fn resize(screen: &mut Screen<'_>, size: Size) {
    let rows = screen.grid.rows();
    let mut top = view_top(screen.history);
    if size.rows > rows {
        grow_rows(screen, size.rows);
    } else if size.rows < rows {
        shrink_rows(screen, size.rows);
        top = view_top(screen.history);
    }
    if size.cols != screen.grid.cols() {
        columns::resize(screen, size.cols, top);
    }
}

/// The line at the top of the view, counted from the oldest line of
/// history, or `None` when the view is on the live screen. More rows can
/// bring it onto the screen, which the offset cannot say, so it is taken
/// before the rows change; fewer rows keep the view back, and it is taken
/// again after.
fn view_top(history: &History) -> Option<usize> {
    let offset = history.offset();
    (offset > 0).then(|| history.len().saturating_sub(offset))
}

/// Adds rows at the top from the newest lines of history, down to the last
/// clear (X39), and blank rows at the bottom after that. The cursors move
/// down with the lines above them, and a view scrolled back keeps its top
/// line while that line is in history.
fn grow_rows(screen: &mut Screen<'_>, rows: u16) {
    let Screen { grid, history, .. } = screen;
    let added = usize::from(rows - grid.rows());
    let pulled = added.min(history.len() - history.settled());
    let cols = grid.cols();
    let mut lines = Vec::with_capacity(usize::from(rows));
    lines.extend(history.take_newest(pulled, cols));
    lines.extend(grid.take_rows());
    lines.resize_with(usize::from(rows), || Row::filled(cols, &Cell::default()));
    grid.set_rows(lines, cols);
    history.set_offset(history.offset().saturating_sub(pulled));
    let pulled = u16::try_from(pulled).unwrap_or(u16::MAX);
    screen.cursor.row += pulled;
    if let Some(saved) = screen.saved {
        saved.row += pulled;
    }
}

/// Removes rows. When the cursor would fall off the bottom, the top rows
/// go into history so it stays on the last row; the rest go from the
/// bottom, and the row left last no longer wraps or keeps padding for them
/// (X17, X31). The saved cursor moves up with its row (X24): to the top
/// row if its row went into history, to the last row if its row went from
/// the bottom.
fn shrink_rows(screen: &mut Screen<'_>, rows: u16) {
    let Screen {
        grid,
        cursor,
        saved,
        history,
        ..
    } = screen;
    let lifted = (cursor.row + 1).saturating_sub(rows);
    let mut lines = grid.take_rows().into_iter();
    for row in lines.by_ref().take(usize::from(lifted)) {
        history.push(row.into());
    }
    let mut kept: Vec<Row> = lines.by_ref().take(usize::from(rows)).collect();
    if lines.next().is_some()
        && let Some(last) = kept.last_mut()
    {
        last.clear_continuation();
    }
    grid.set_rows(kept, grid.cols());
    cursor.row = cursor.row.min(rows - 1);
    if let Some(saved) = saved {
        saved.row = saved.row.saturating_sub(lifted).min(rows - 1);
    }
}

/// A cell during reflow, with the row ends it carries: the end of a row
/// that wraps, or padding for a wide character on the next row.
#[derive(Debug, Clone, Default, PartialEq)]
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

    /// Whether the cell shows something and is not padding: it takes a
    /// column of whatever row it lands on.
    fn shows(&self) -> bool {
        !self.padding && !shows_nothing(&self.cell)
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

/// `row` as slots, each carrying its cell's ends.
fn slots(row: Row) -> Vec<Slot> {
    let ends = row.ends().to_vec();
    let mut slots: Vec<Slot> = row
        .cells
        .into_iter()
        .map(|cell| Slot {
            cell,
            ..Slot::default()
        })
        .collect();
    for (col, end) in ends {
        if let Some(slot) = slots.get_mut(usize::from(col)) {
            match end {
                End::Wrap => slot.wrap = true,
                End::Padding => slot.padding = true,
            }
        }
    }
    slots
}

/// `slots` as a row, each cell keeping its slot's ends. A wide character
/// left without its spacer is blanked, unless it is the row's only cell (X2).
fn row(slots: Vec<Slot>) -> Row {
    let mut row = Row::of(Vec::with_capacity(slots.len()));
    for (col, slot) in slots.into_iter().enumerate() {
        let col = u16::try_from(col).unwrap_or(u16::MAX);
        if slot.wrap {
            row.add(col, End::Wrap);
        }
        if slot.padding {
            row.add(col, End::Padding);
        }
        row.cells.push(slot.cell);
    }
    row.blank_orphans();
    row
}

#[cfg(test)]
mod tests;
