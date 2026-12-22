//! The message row: text drawn over the status bar's row of a client's
//! frame, or over its bottom row without a bar.

use flummux_protocol::{Attrs, Cell, CellWidth, Color, Size};

use super::BorderStyle;
use crate::format::Span;
use crate::screen::{attach_marks, leading_marks, line_cells, text_width};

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
/// characters show as U+FFFD. A combining mark belongs to the character
/// before it: marks that start a span join the cell before it, as they
/// would on a terminal, and once a character has been cut off the row,
/// nothing after it is laid out, so no later mark joins an earlier cell.
pub(crate) fn styled_cells(spans: &[Span], cols: u16) -> Vec<Cell> {
    let mut cells = Vec::new();
    for span in spans {
        let text = join_leading_marks(&mut cells, &span.text);
        let left = cols.saturating_sub(u16::try_from(cells.len()).unwrap_or(u16::MAX));
        let width = text_width(text);
        cells.extend(
            line_cells(text, left)
                .into_iter()
                .take(width.min(usize::from(left)))
                .map(|cell| Cell {
                    fg: span.style.fg,
                    bg: span.style.bg,
                    attrs: span.style.attrs,
                    ..cell
                }),
        );
        if width > usize::from(left) {
            break;
        }
    }
    cells
}

/// Attaches the combining marks that start `text` to the last cell of
/// `cells` that is not a wide character's spacer, and gives the rest of
/// `text`. With no such cell, gives `text` whole.
fn join_leading_marks<'t>(cells: &mut [Cell], text: &'t str) -> &'t str {
    let (marks, rest) = text.split_at(leading_marks(text));
    let last = cells
        .iter_mut()
        .rev()
        .find(|cell| cell.width != CellWidth::WideSpacer);
    match last {
        Some(cell) if !marks.is_empty() => {
            attach_marks(cell, marks);
            rest
        }
        _ => text,
    }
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
