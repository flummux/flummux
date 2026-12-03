//! Line feeds and scrolling.

use crate::cell::Cell;
use crate::terminal::Emulator;

/// LF: one row down, scrolling the region when the cursor is on its bottom
/// row. Below the region the cursor stops at the bottom of the screen. A
/// pending wrap stays pending.
pub(crate) fn linefeed(emu: &mut Emulator) {
    let next = emu.cursor.row + 1;
    if next == emu.region.1 {
        scroll_up(emu, 1);
    } else if next < emu.grid.rows() {
        emu.cursor.row = next;
    }
}

/// Moves the scroll region's rows up by `lines`, filling the bottom with
/// blank rows in the pen's background.
pub(crate) fn scroll_up(emu: &mut Emulator, lines: u16) {
    let (top, bottom) = emu.region;
    let blank = Cell::blank_with_bg(emu.pen.bg);
    emu.grid.scroll_up(top, bottom, lines, &blank);
}
