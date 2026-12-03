//! Printing characters: wrapping, wide characters and combining marks.

use crate::cell::{Cell, Width};
use crate::edit;
use crate::terminal::Emulator;
use crate::width::printable_width;

/// What a wide character becomes in a screen too narrow to hold it.
const TOO_WIDE: char = '?';

/// Prints `c` at the cursor. A control character prints nothing; a
/// zero-width one joins the cell before the cursor as a mark.
pub(crate) fn input(emu: &mut Emulator, c: char) {
    match printable_width(c) {
        None => {}
        Some(0) => add_mark(emu, c),
        Some(1) => print_narrow(emu, c),
        Some(_) if emu.grid.cols() < 2 => print_narrow(emu, TOO_WIDE),
        Some(_) => print_wide(emu, c),
    }
}

/// Adds `mark` to the cell a mark printed now belongs to: the one before
/// the cursor, or the cursor's own while a wrap is pending (the cursor then
/// stays on the cell it just printed), and the wide character itself if that
/// cell is its spacer. At column 0 with no wrap pending it is the cursor's
/// own cell, so the mark lands on whatever is there.
fn add_mark(emu: &mut Emulator, mark: char) {
    let row = emu.cursor.row;
    let mut col = emu.cursor.col;
    if !emu.cursor.pending_wrap {
        col = col.saturating_sub(1);
    }
    if emu
        .grid
        .cell(row, col)
        .is_some_and(|cell| cell.width == Width::WideSpacer)
    {
        col = col.saturating_sub(1);
    }
    let cap = emu.config.max_marks;
    if let Some(cell) = emu.grid.cell_mut(row, col) {
        cell.push_mark(mark, cap);
    }
}

fn print_narrow(emu: &mut Emulator, c: char) {
    if emu.cursor.pending_wrap {
        wrap_line(emu);
    }
    write(emu, c, Width::Normal);
    advance(emu);
}

/// Prints a two-column character. One that would not fit before the end of
/// the row leaves a blank there and goes on the next row.
fn print_wide(emu: &mut Emulator, c: char) {
    if emu.cursor.pending_wrap {
        wrap_line(emu);
    }
    if emu.cursor.col + 1 >= emu.grid.cols() {
        write(emu, ' ', Width::Normal);
        wrap_line(emu);
    }
    write(emu, c, Width::Wide);
    emu.cursor.col += 1;
    write(emu, ' ', Width::WideSpacer);
    advance(emu);
}

/// Moves past the cell just written, or leaves a wrap pending at the last
/// column.
fn advance(emu: &mut Emulator) {
    if emu.cursor.col + 1 < emu.grid.cols() {
        emu.cursor.col += 1;
    } else {
        emu.cursor.pending_wrap = true;
    }
}

/// Moves the cursor to the start of the next row, scrolling at the bottom
/// of the region, and marks the row it leaves as wrapped onto the next.
pub(crate) fn wrap_line(emu: &mut Emulator) {
    if let Some(row) = emu.grid.row_mut(emu.cursor.row) {
        row.wrapped = true;
    }
    if emu.cursor.row + 1 >= emu.region.1 {
        edit::linefeed(emu);
    } else {
        emu.cursor.row += 1;
    }
    emu.cursor.col = 0;
    emu.cursor.pending_wrap = false;
}

/// Replaces the cell at the cursor with `c` in the pen's colours. A wide
/// character it overwrites half of loses its other half. Writing the last
/// column ends the row, so the row is no longer wrapped until a wrap sets
/// it again.
fn write(emu: &mut Emulator, c: char, width: Width) {
    let (row, col) = (emu.cursor.row, emu.cursor.col);
    let last = emu.grid.cols() - 1;
    let old = emu
        .grid
        .cell(row, col)
        .map_or(Width::Normal, |cell| cell.width);
    let cell = Cell::printed(c, width, &emu.pen);
    let Some(line) = emu.grid.row_mut(row) else {
        return;
    };
    let col = usize::from(col);
    match old {
        Width::Wide if col < usize::from(last) => {
            if let Some(spacer) = line.cells.get_mut(col + 1) {
                spacer.width = Width::Normal;
            }
        }
        Width::Wide | Width::WideSpacer if col > 0 => {
            if let Some(wide) = line.cells.get_mut(col - 1) {
                wide.clear_wide();
            }
        }
        _ => {}
    }
    if col == usize::from(last) {
        line.wrapped = false;
    }
    if let Some(target) = line.cells.get_mut(col) {
        *target = cell;
    }
}

#[cfg(test)]
mod tests;
