//! Operations on the protocol's [`Cell`] that the emulator needs.
//!
//! The emulator never sets `Attrs::BLINK`: the cells it replaces never
//! carried it, and SGR handling must keep it that way.

use flummux_protocol::{Cell, CellWidth, Color, MAX_ZEROWIDTH};

/// Appends `mark` to `cell` unless it already holds [`MAX_ZEROWIDTH`] marks.
pub(crate) fn push_mark(cell: &mut Cell, mark: char) {
    if cell.zerowidth.len() < MAX_ZEROWIDTH {
        cell.zerowidth.push(mark);
    }
}

/// Turns the first half of a wide character into a blank `Normal` cell,
/// keeping its colours and attributes.
pub(crate) fn clear_wide(cell: &mut Cell) {
    cell.ch = ' ';
    cell.width = CellWidth::Normal;
    cell.zerowidth = Vec::new();
}

/// `ch` printed with `pen`'s colours and attributes.
pub(crate) fn printed(ch: char, width: CellWidth, pen: &Cell) -> Cell {
    Cell {
        ch,
        zerowidth: Vec::new(),
        width,
        fg: pen.fg,
        bg: pen.bg,
        attrs: pen.attrs,
    }
}

/// A blank cell with background `bg`, as erasing and scrolling leave.
pub(crate) fn blank_with_bg(bg: Color) -> Cell {
    Cell {
        bg,
        ..Cell::blank()
    }
}
