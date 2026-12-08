//! The message row: text drawn over the bottom row of a client's frame.

use flummux_protocol::{Attrs, Cell, Size};

/// Draws `text`, laid out by [`line_cells`](crate::screen::line_cells) for the
/// width of `size`, in reverse video over the last row of `frame`, a grid of
/// `size`. The whole row is the message's background. Wide characters keep
/// their spacer cell, control characters, which a terminal would act on, show
/// as spaces, and bidi formatting and zero-width characters show as U+FFFD.
pub(crate) fn overlay_message(frame: &mut [Cell], size: Size, text: &[Cell]) {
    let cols = usize::from(size.cols);
    let Some(first) = usize::from(size.rows).checked_sub(1).map(|r| r * cols) else {
        return;
    };
    let Some(row) = frame.get_mut(first..first + cols) else {
        return;
    };
    let mut laid_out = text.iter();
    for cell in row {
        *cell = laid_out.next().cloned().unwrap_or_else(Cell::blank);
        cell.attrs = Attrs::REVERSE;
    }
}
