//! The message row: text drawn over the bottom row of a client's frame.

use flummux_protocol::{Attrs, Cell, Size};

/// Draws `text` in reverse video over the last row of `frame`, a grid of
/// `size`. The whole row is the message's background, text beyond the width
/// is cut, and control characters, which a terminal would act on, show as
/// spaces.
pub(crate) fn overlay_message(frame: &mut [Cell], size: Size, text: &str) {
    let cols = usize::from(size.cols);
    let Some(first) = usize::from(size.rows).checked_sub(1).map(|r| r * cols) else {
        return;
    };
    let Some(row) = frame.get_mut(first..first + cols) else {
        return;
    };
    let mut chars = text.chars().map(|c| if c.is_control() { ' ' } else { c });
    for cell in row {
        *cell = Cell::blank();
        cell.ch = chars.next().unwrap_or(' ');
        cell.attrs = Attrs::REVERSE;
    }
}
