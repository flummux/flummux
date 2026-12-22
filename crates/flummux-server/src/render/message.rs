//! The message row: text drawn over the status bar's row of a client's
//! frame, or over its bottom row without a bar.

use flummux_protocol::{Attrs, Cell, Color, Size};

use super::BorderStyle;

/// The message row's own style: reverse video in the default colours. A
/// message's `#[default]` returns to it, and the row is padded in it.
pub(crate) const MESSAGE_STYLE: BorderStyle = BorderStyle {
    fg: Color::Default,
    bg: Color::Default,
    attrs: Attrs::REVERSE,
};

/// Draws `cells`, laid out by [`styled_cells`](super::styled_cells) for the
/// width of `size`, over the last row of `frame`, a grid of `size`, and pads
/// the rest of the row with blanks in [`MESSAGE_STYLE`]: the whole row is the
/// message's.
pub(crate) fn overlay_message(frame: &mut [Cell], size: Size, cells: &[Cell]) {
    if let Some(last) = size.rows.checked_sub(1) {
        overlay_message_at(frame, size, last, cells);
    }
}

/// Like [`overlay_message`], over the row `row` of `frame` instead of the
/// last. A row outside the frame is left alone.
pub(crate) fn overlay_message_at(frame: &mut [Cell], size: Size, row: u16, cells: &[Cell]) {
    let cols = usize::from(size.cols);
    let first = usize::from(row) * cols;
    let Some(row) = frame.get_mut(first..first + cols) else {
        return;
    };
    let pad = Cell {
        fg: MESSAGE_STYLE.fg,
        bg: MESSAGE_STYLE.bg,
        attrs: MESSAGE_STYLE.attrs,
        ..Cell::blank()
    };
    let mut laid_out = cells.iter();
    for cell in row {
        *cell = laid_out.next().cloned().unwrap_or_else(|| pad.clone());
    }
}
