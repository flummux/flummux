//! Cursor motion.

use crate::terminal::Emulator;

/// BS: one column left, unless at the first.
pub(crate) fn backspace(emu: &mut Emulator) {
    if emu.cursor.col > 0 {
        emu.cursor.col -= 1;
        emu.cursor.pending_wrap = false;
    }
}

/// CR: to the first column.
pub(crate) fn carriage_return(emu: &mut Emulator) {
    emu.cursor.col = 0;
    emu.cursor.pending_wrap = false;
}

/// HT: to the next tab stop, or the last column if there is none. With a
/// wrap pending it wraps instead. A blank cell the tab starts from takes a
/// tab character.
pub(crate) fn tab(emu: &mut Emulator) {
    if emu.cursor.pending_wrap {
        crate::print::wrap_line(emu);
        return;
    }
    let (row, col) = (emu.cursor.row, emu.cursor.col);
    if let Some(cell) = emu.grid.cell_mut(row, col)
        && cell.ch == ' '
    {
        cell.ch = '\t';
    }
    let last = emu.grid.cols() - 1;
    let mut next = col;
    while next < last {
        next += 1;
        if emu.tabs.get(usize::from(next)).copied().unwrap_or(false) {
            break;
        }
    }
    emu.cursor.col = next;
}
