//! The `[offset/history]` marker in the corner of a pane that is scrolled
//! back.

use flummux_protocol::{Attrs, Cell, CellWidth, Size};

use crate::layout::Rect;

/// Draws `[offset/history]` in reverse video over the top-right corner of
/// the pane at `rect`, in `cells`, a grid of `client`. A marker wider than
/// the pane, or than the part of it the client shows, is cut at its right.
pub(super) fn overlay_scroll_marker(
    cells: &mut [Cell],
    client: Size,
    rect: Rect,
    offset: usize,
    history: usize,
) {
    let shown = rect.cols.min(client.cols.saturating_sub(rect.col));
    if shown == 0 || rect.row >= client.rows {
        return;
    }
    let label: Vec<char> = format!("[{offset}/{history}]")
        .chars()
        .take(usize::from(shown))
        .collect();
    let width = u16::try_from(label.len()).unwrap_or(shown);
    let first = usize::from(rect.row) * usize::from(client.cols) + usize::from(rect.col);
    let row = &mut cells[first..first + usize::from(shown)];
    let start = usize::from(shown - width);
    if start > 0 && row[start - 1].width == CellWidth::Wide {
        row[start - 1] = Cell::blank();
    }
    for (cell, ch) in row[start..].iter_mut().zip(label) {
        *cell = Cell::blank();
        cell.ch = ch;
        cell.attrs = Attrs::REVERSE;
    }
}
