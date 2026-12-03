//! Composes a window's panes and the borders between them into one grid.

use flummux_protocol::{Cell, CellWidth, Cursor, Size};

use super::Grid;
use super::glyphs::{Neighbours, glyph};
use super::highlight::Pulse;
use super::scroll_marker::overlay_scroll_marker;
use super::style::Look;
use crate::command::Axis;
use crate::layout::{Rect, Separator};
use crate::screen::Snapshot;

/// One pane's place in the window and what it shows.
pub(crate) struct PaneView {
    /// Where the pane sits in the window.
    pub(crate) rect: Rect,
    /// What the pane currently shows.
    pub(crate) snapshot: Snapshot,
    /// A highlight that pulses over the border colour around this pane.
    pub(crate) border: Option<Pulse>,
    /// How far back into history the pane is scrolled and how much history
    /// it has, when it is scrolled at all.
    pub(crate) scroll: Option<(usize, usize)>,
}

/// Everything needed to draw one window.
pub(crate) struct View {
    /// The panes to draw.
    pub(crate) panes: Vec<PaneView>,
    /// The borders between them.
    pub(crate) separators: Vec<Separator>,
    /// The index in `panes` of the pane that has focus.
    pub(crate) active: usize,
}

#[cfg(test)]
impl View {
    /// A window of one pane drawn at the origin, with no borders.
    pub(crate) fn single(snapshot: Snapshot) -> Self {
        Self {
            panes: vec![PaneView {
                rect: Rect {
                    col: 0,
                    row: 0,
                    cols: snapshot.size.cols,
                    rows: snapshot.size.rows,
                },
                snapshot,
                border: None,
                scroll: None,
            }],
            separators: Vec::new(),
            active: 0,
        }
    }
}

/// Draws `view` into a `client`-sized grid.
///
/// Panes are clipped to their rectangle and to the client, and cells their
/// snapshot does not cover are blank. Borders are drawn as `look` says. The cursor is the active pane's, hidden
/// when it falls outside its pane or the client.
pub(crate) fn compose(client: Size, view: &View, look: &Look) -> Grid {
    let mut cells = vec![Cell::blank(); client.area()];
    for pane in &view.panes {
        blit_pane(&mut cells, client, pane);
        if let Some((offset, history)) = pane.scroll {
            overlay_scroll_marker(&mut cells, client, pane.rect, offset, history);
        }
    }
    let active = view.panes.get(view.active);
    draw_borders(&mut cells, client, view, look);
    Grid {
        size: client,
        cells,
        cursor: active.map_or_else(hidden_cursor, |p| pane_cursor(client, p)),
        modes: active.map(|p| p.snapshot.modes).unwrap_or_default(),
    }
}

/// A cursor that is not drawn.
fn hidden_cursor() -> Cursor {
    Cursor {
        row: 0,
        col: 0,
        visible: false,
    }
}

/// The pane's cursor in window coordinates.
fn pane_cursor(client: Size, pane: &PaneView) -> Cursor {
    let local = pane.snapshot.cursor;
    let row = pane.rect.row.saturating_add(local.row);
    let col = pane.rect.col.saturating_add(local.col);
    let inside = local.row < pane.rect.rows
        && local.col < pane.rect.cols
        && local.row < pane.snapshot.size.rows
        && local.col < pane.snapshot.size.cols
        && row < client.rows
        && col < client.cols;
    Cursor {
        row,
        col,
        visible: local.visible && inside,
    }
}

/// Copies the part of a pane's snapshot that fits its rectangle and the client.
fn blit_pane(cells: &mut [Cell], client: Size, pane: &PaneView) {
    let (rect, snap) = (pane.rect, &pane.snapshot);
    let client_cols = usize::from(client.cols);
    let snap_cols = usize::from(snap.size.cols);
    let visible_cols = client.cols.saturating_sub(rect.col);
    let width = usize::from(rect.cols.min(snap.size.cols).min(visible_cols));
    let height = rect
        .rows
        .min(snap.size.rows)
        .min(client.rows.saturating_sub(rect.row));
    if width == 0 {
        return;
    }
    for row in 0..usize::from(height) {
        let src = &snap.cells[row * snap_cols..row * snap_cols + width];
        let start = (usize::from(rect.row) + row) * client_cols + usize::from(rect.col);
        let dst = &mut cells[start..start + width];
        dst.clone_from_slice(src);
        // A `Wide` in the last copied column lost its spacer; the protocol
        // requires them together.
        if dst[width - 1].width == CellWidth::Wide {
            dst[width - 1] = Cell::blank();
        }
    }
}

/// Draws every separator cell in the active style when it belongs to the
/// active pane and the ordinary style otherwise.
fn draw_borders(cells: &mut [Cell], client: Size, view: &View, look: &Look) {
    for sep in &view.separators {
        for row in sep.rect.row..sep.rect.bottom().min(client.rows) {
            for col in sep.rect.col..sep.rect.right().min(client.cols) {
                let index = usize::from(row) * usize::from(client.cols) + usize::from(col);
                let mut cell = Cell::blank();
                cell.ch = border_glyph(&view.separators, look, sep.axis, col, row);
                let mut style = if is_active_border(view, sep.axis, col, row) {
                    look.active_border
                } else {
                    look.border
                };
                if let Some(pulse) = highlight_at(&view.panes, col, row) {
                    style = pulse.style(style);
                }
                cell.fg = style.fg;
                cell.bg = style.bg;
                cell.attrs = style.attrs;
                cells[index] = cell;
            }
        }
    }
}

/// Whether the border cell at `col`, `row` is drawn in the active colour.
///
/// A window of exactly two panes shares one border between them, which is
/// split in half so that each pane owns one half (see [`two_pane_owner`]).
/// With more panes, every border cell next to the active pane is coloured.
fn is_active_border(view: &View, axis: Axis, col: u16, row: u16) -> bool {
    match two_pane_owner(view, axis, col, row) {
        Some(owner) => owner == view.active,
        None => view
            .panes
            .get(view.active)
            .is_some_and(|pane| grown(pane.rect).contains(col, row)),
    }
}

/// The pane that owns the border cell at `col`, `row` in a two-pane window,
/// chosen as tmux does: on a vertical border the left pane owns the upper
/// half (rows up to the window's middle row) and the right pane the rest;
/// on a horizontal border the top pane owns the left half and the bottom
/// pane the rest. `None` when the window does not have exactly two panes.
fn two_pane_owner(view: &View, axis: Axis, col: u16, row: u16) -> Option<usize> {
    let [a, b] = view.panes.as_slice() else {
        return None;
    };
    let window_cols = a.rect.right().max(b.rect.right());
    let window_rows = a.rect.bottom().max(b.rect.bottom());
    let (a_first, first_half) = match axis {
        Axis::LeftRight => (a.rect.col < b.rect.col, row <= window_rows / 2),
        Axis::TopBottom => (a.rect.row < b.rect.row, col <= window_cols / 2),
    };
    Some(usize::from(a_first != first_half))
}

/// The style of the last highlighted pane whose grown rectangle covers the
/// cell at `col`, `row`.
fn highlight_at(panes: &[PaneView], col: u16, row: u16) -> Option<Pulse> {
    panes
        .iter()
        .rev()
        .find(|pane| pane.border.is_some() && grown(pane.rect).contains(col, row))
        .and_then(|pane| pane.border)
}

/// `rect` extended by one cell on every side.
fn grown(rect: Rect) -> Rect {
    let col = rect.col.saturating_sub(1);
    let row = rect.row.saturating_sub(1);
    Rect {
        col,
        row,
        cols: rect.right().saturating_add(1) - col,
        rows: rect.bottom().saturating_add(1) - row,
    }
}

/// Whether any separator covers the cell at `col`, `row`.
fn is_border(separators: &[Separator], col: Option<u16>, row: Option<u16>) -> bool {
    match (col, row) {
        (Some(c), Some(r)) => separators.iter().any(|s| s.rect.contains(c, r)),
        _ => false,
    }
}

/// The glyph for the border cell at `col`, `row`, chosen by which
/// neighbours are border cells.
fn border_glyph(separators: &[Separator], look: &Look, axis: Axis, col: u16, row: u16) -> char {
    let near = Neighbours::NONE
        .with(
            Neighbours::UP,
            is_border(separators, Some(col), row.checked_sub(1)),
        )
        .with(
            Neighbours::DOWN,
            is_border(separators, Some(col), row.checked_add(1)),
        )
        .with(
            Neighbours::LEFT,
            is_border(separators, col.checked_sub(1), Some(row)),
        )
        .with(
            Neighbours::RIGHT,
            is_border(separators, col.checked_add(1), Some(row)),
        );
    glyph(look.lines, near, axis)
}

#[cfg(test)]
mod tests;
