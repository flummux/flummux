//! The message row: text drawn over the bottom row of a client's frame.

use flummux_protocol::{Attrs, Cell, Color, Size};

use super::BorderStyle;
use crate::format::Span;
use crate::screen::{line_cells, text_width};

/// The message row's own style: reverse video in the default colours. A
/// message's `#[default]` returns to it, and the row is padded in it.
pub(crate) const MESSAGE_STYLE: BorderStyle = BorderStyle {
    fg: Color::Default,
    bg: Color::Default,
    attrs: Attrs::REVERSE,
};

/// The cells of `spans` laid out one after another on a row of `cols`
/// columns, each cell in the colours and attributes of its span, and none
/// past the row. Each span is laid out by
/// [`line_cells`](crate::screen::line_cells) in the columns left to it, so
/// wide characters keep their spacer cell, control characters, which a
/// terminal would act on, show as spaces, and bidi formatting and zero-width
/// characters show as U+FFFD.
pub(crate) fn styled_cells(spans: &[Span], cols: u16) -> Vec<Cell> {
    let mut cells = Vec::new();
    for span in spans {
        let left = cols.saturating_sub(u16::try_from(cells.len()).unwrap_or(u16::MAX));
        if left == 0 {
            break;
        }
        let used = text_width(&span.text).min(usize::from(left));
        cells.extend(
            line_cells(&span.text, left)
                .into_iter()
                .take(used)
                .map(|cell| Cell {
                    fg: span.style.fg,
                    bg: span.style.bg,
                    attrs: span.style.attrs,
                    ..cell
                }),
        );
    }
    cells
}

/// Draws `cells`, laid out by [`styled_cells`] for the width of `size`, over
/// the last row of `frame`, a grid of `size`, and pads the rest of the row
/// with blanks in [`MESSAGE_STYLE`]: the whole row is the message's.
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
