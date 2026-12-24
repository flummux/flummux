//! Drawing the preview under a tree's list: the screens of panes side by
//! side, each cut to its column, with a label over it.

use flummux_protocol::{Attrs, Cell, CellWidth, Cursor, CursorStyle, Size, TermModes};

use super::floating::{draw_panel, index, label_box};
use super::glyphs::{Neighbours, float_glyph};
use super::style::{BorderStyle, Look};
use super::{Grid, row_of};
use crate::floating::tree::preview::Strip;
use crate::layout::Rect;
use crate::screen::{Screen, push_row};
use crate::settings::PickerOptions;

/// The columns from an arrow to the line beside it.
const ARROW_TO_LINE: u16 = 2;

/// One pane in a preview.
pub(crate) struct Column<'a> {
    /// The pane's screen.
    pub(crate) screen: &'a dyn Screen,
    /// What its label says, if it has one.
    pub(crate) label: Option<String>,
    /// Whether its label is in the active colour.
    pub(crate) active: bool,
}

/// The rows of a preview of `size`: `columns` are the items `strip` shows,
/// parted by lines, with an arrow half way down each side where items are
/// left out.
pub(crate) fn preview_rows(
    size: Size,
    strip: &Strip,
    columns: &[Column<'_>],
    look: &Look,
    picker: PickerOptions,
) -> Vec<Vec<Cell>> {
    let mut grid = blank_grid(size);
    for (place, column) in strip.columns.iter().zip(columns) {
        let within = Rect {
            col: place.start,
            row: 0,
            cols: place.end - place.start,
            rows: size.rows,
        };
        draw_screen(&mut grid, within, column.screen);
        let colour = if column.active {
            picker.active
        } else {
            picker.colour
        };
        let style = BorderStyle {
            fg: colour,
            ..BorderStyle::PLAIN
        };
        let label = column.label.as_deref();
        if let Some(panel) = label.and_then(|text| label_box(text, style, within)) {
            draw_panel(&mut grid, &panel, look);
        }
    }
    let parted = strip.columns.len().saturating_sub(1);
    for place in &strip.columns[..parted] {
        draw_line(&mut grid, place.end, look);
    }
    if strip.left {
        draw_line(&mut grid, ARROW_TO_LINE, look);
        draw_arrow(&mut grid, 0, '<', look);
    }
    if strip.right {
        let last = size.cols.saturating_sub(1);
        draw_line(&mut grid, last.saturating_sub(ARROW_TO_LINE), look);
        draw_arrow(&mut grid, last, '>', look);
    }
    (0..usize::from(size.rows))
        .map(|row| row_of(&grid, row).to_vec())
        .collect()
}

/// A blank grid of `size`.
fn blank_grid(size: Size) -> Grid {
    Grid {
        size,
        cells: vec![Cell::blank(); size.area()],
        cursor: Cursor {
            row: 0,
            col: 0,
            visible: false,
            style: CursorStyle::default(),
        },
        modes: TermModes::default(),
    }
}

/// The first column and row of a pane of size `pane` that show in a `view`
/// smaller than it: a third of the view before the `cursor`, given as its
/// column and row, but not so far that the view passes the pane's end. The
/// top left while the cursor is hidden.
fn crop(pane: Size, cursor: Option<(u16, u16)>, view: Size) -> (u16, u16) {
    let (col, row) = cursor.unwrap_or_default();
    let first = |cursor: u16, pane: u16, view: u16| {
        cursor
            .saturating_sub(view / 3)
            .min(pane.saturating_sub(view))
    };
    (
        first(col, pane.cols, view.cols),
        first(row, pane.rows, view.rows),
    )
}

/// Draws the part of the live `screen` that fits `within`, its cursor in
/// reverse.
fn draw_screen(grid: &mut Grid, within: Rect, screen: &dyn Screen) {
    let cursor = screen.live_cursor();
    let cursor = cursor.visible.then_some((cursor.col, cursor.row));
    let (first_col, first_row) = crop(screen.size(), cursor, within.size());
    for row in 0..within.rows {
        let cells = screen.live_row(first_row + row);
        let mut shown = Vec::with_capacity(usize::from(within.cols));
        push_row(
            &mut shown,
            cells.get(usize::from(first_col)..).unwrap_or_default(),
            within.cols,
        );
        if let Some(half) = shown.first_mut()
            && half.width == CellWidth::WideSpacer
        {
            *half = Cell::blank();
        }
        if let Some((col, _)) = cursor.filter(|&(_, at)| at == first_row + row) {
            reverse(&mut shown, usize::from(col - first_col));
        }
        let start = index(grid, usize::from(row), usize::from(within.col));
        grid.cells[start..start + shown.len()].clone_from_slice(&shown);
    }
}

/// Reverses the character at column `col` of `row`, both cells of a wide one.
fn reverse(row: &mut [Cell], col: usize) {
    let width = |col: usize| row.get(col).map(|cell| cell.width);
    let (first, last) = match width(col) {
        Some(CellWidth::Wide) => (col, col + 1),
        Some(CellWidth::WideSpacer) => (col.saturating_sub(1), col),
        Some(CellWidth::Normal) | None => (col, col),
    };
    for cell in row.iter_mut().take(last + 1).skip(first) {
        cell.attrs = cell.attrs | Attrs::REVERSE;
    }
}

/// Draws a line down column `col`.
fn draw_line(grid: &mut Grid, col: u16, look: &Look) {
    let near = Neighbours::NONE
        .with(Neighbours::UP, true)
        .with(Neighbours::DOWN, true);
    let line = look.active_border.cell(float_glyph(look.lines, near));
    for row in 0..usize::from(grid.size.rows) {
        let at = index(grid, row, usize::from(col));
        grid.cells[at] = line.clone();
    }
}

/// Draws `arrow` half way down column `col`.
fn draw_arrow(grid: &mut Grid, col: u16, arrow: char, look: &Look) {
    let at = index(grid, usize::from(grid.size.rows / 2), usize::from(col));
    grid.cells[at] = look.active_border.cell(arrow);
}

#[cfg(test)]
mod tests;
