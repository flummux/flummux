//! The message row: text drawn over the bottom row of a client's frame.

use flummux_protocol::{Attrs, Cell, Size};

use crate::screen::line_cells;

/// Draws `text` in reverse video over the last row of `frame`, a grid of
/// `size`. The whole row is the message's background and text beyond the
/// width is cut. Characters are laid out as a terminal would draw them, so
/// wide characters keep their spacer cell, and control characters, which
/// a terminal would act on, show as spaces.
pub(crate) fn overlay_message(frame: &mut [Cell], size: Size, text: &str) {
    let cols = usize::from(size.cols);
    let Some(first) = usize::from(size.rows).checked_sub(1).map(|r| r * cols) else {
        return;
    };
    let Some(row) = frame.get_mut(first..first + cols) else {
        return;
    };
    let mut laid_out = line_cells(text, size.cols).into_iter();
    for cell in row {
        *cell = laid_out.next().unwrap_or_else(Cell::blank);
        cell.attrs = Attrs::REVERSE;
    }
}
