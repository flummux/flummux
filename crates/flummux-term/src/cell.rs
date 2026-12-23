//! Operations on the protocol's [`Cell`] that the emulator needs.
//!
//! No cell the emulator writes carries `Attrs::BLINK`: SGR accepts blink
//! (5, 6) and ignores it (see `crate::sgr`, test `blink_is_never_set`), and
//! SGR handling must keep it that way.

use flummux_protocol::{Attrs, Cell, CellWidth, Color, MAX_ZEROWIDTH, Marks};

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
    cell.zerowidth = Marks::new();
}

/// The second half of the wide character `wide`, as printing it writes one:
/// a space in its colours and attributes.
pub(crate) fn spacer_after(wide: &Cell) -> Cell {
    Cell {
        ch: ' ',
        zerowidth: Marks::new(),
        width: CellWidth::WideSpacer,
        ..*wide
    }
}

/// The colours and attributes printed characters take. Erasing and
/// scrolling use only the background.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pen {
    pub(crate) fg: Color,
    pub(crate) bg: Color,
    pub(crate) attrs: Attrs,
}

impl Default for Pen {
    fn default() -> Pen {
        Pen {
            fg: Color::Default,
            bg: Color::Default,
            attrs: Attrs::EMPTY,
        }
    }
}

/// `ch` printed with `pen`'s colours and attributes.
pub(crate) fn printed(ch: char, width: CellWidth, pen: &Pen) -> Cell {
    Cell {
        ch,
        zerowidth: Marks::new(),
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
