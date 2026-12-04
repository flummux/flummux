//! Line feeds, scrolling, erasing, and inserting and deleting cells and
//! rows.
//!
//! Every count is clamped to the screen before any work is done, so a
//! sequence costs at most a screen's worth of cell writes. Erased cells take
//! the pen's background. An edit that cuts a wide character in half blanks
//! the other half.

use flummux_protocol::Cell;

use crate::cell::blank_with_bg;
use crate::terminal::Emulator;

/// LF: one row down, scrolling the region when the cursor is on its bottom
/// row. Below the region the cursor stops at the bottom of the screen. A
/// pending wrap stays pending.
pub(crate) fn linefeed(emu: &mut Emulator) {
    let next = emu.cursor.row + 1;
    if next == emu.region.bottom {
        scroll_up(emu, 1);
    } else if next < emu.grid.rows() {
        emu.cursor.row = next;
    }
}

/// Moves the scroll region's rows up by `lines`, filling the bottom with
/// blank rows in the pen's background.
pub(crate) fn scroll_up(emu: &mut Emulator, lines: u16) {
    let region = emu.region;
    let lines = lines.min(region.bottom - region.top);
    emu.grid
        .scroll_up(region.top, region.bottom, lines, &blank(emu));
    emu.wrote(usize::from(lines) * usize::from(emu.grid.cols()));
}

/// IL: inserts `count` blank rows at the cursor's, pushing the rows below
/// it down and off the bottom of the region. Outside the region it does
/// nothing.
pub(crate) fn insert_lines(emu: &mut Emulator, count: u16) {
    shift_lines(emu, count, true);
}

/// DL: deletes `count` rows from the cursor's down, pulling the rows below
/// them up and filling the bottom of the region with blank rows. Outside
/// the region it does nothing.
pub(crate) fn delete_lines(emu: &mut Emulator, count: u16) {
    shift_lines(emu, count, false);
}

/// Moves the rows from the cursor's to the bottom of the region by
/// `count`, at most the rows there are, down when `insert` and up
/// otherwise, and blanks the rows left behind.
fn shift_lines(emu: &mut Emulator, count: u16, insert: bool) {
    let (row, region) = (emu.cursor.row, emu.region);
    if !region.contains(row) {
        return;
    }
    let lines = count.min(region.bottom - row);
    let blank = blank(emu);
    if insert {
        emu.grid.scroll_down(row, region.bottom, lines, &blank);
    } else {
        emu.grid.scroll_up(row, region.bottom, lines, &blank);
    }
    emu.wrote(usize::from(lines) * usize::from(emu.grid.cols()));
}

/// ICH: inserts `count` blank cells at the cursor, pushing the rest of the
/// row right and off its end.
pub(crate) fn insert_blank(emu: &mut Emulator, count: u16) {
    shift_cells(emu, count, true);
}

/// DCH: deletes `count` cells from the cursor on, pulling the rest of the
/// row left and filling its end with blanks.
pub(crate) fn delete_chars(emu: &mut Emulator, count: u16) {
    shift_cells(emu, count, false);
}

/// Moves the cells from the cursor to the end of the row by `count`, at
/// most the cells there are, right when `insert` and left otherwise, and
/// blanks the cells left behind. The row's last cell is replaced, so the row
/// no longer wraps.
fn shift_cells(emu: &mut Emulator, count: u16, insert: bool) {
    let blank = blank(emu);
    let col = usize::from(emu.cursor.col);
    let Some(line) = emu.grid.row_mut(emu.cursor.row) else {
        return;
    };
    let Some(tail) = line.cells.get_mut(col..) else {
        return;
    };
    let count = usize::from(count).min(tail.len());
    let vacated = if insert {
        tail.rotate_right(count);
        0..count
    } else {
        tail.rotate_left(count);
        tail.len() - count..tail.len()
    };
    tail[vacated].fill(blank);
    let moved = tail.len();
    line.wrapped = false;
    let fixed = line.blank_orphans();
    emu.wrote(moved + fixed);
}

/// ECH: blanks `count` cells from the cursor on, stopping at the end of
/// the row.
pub(crate) fn erase_chars(emu: &mut Emulator, count: u16) {
    let col = usize::from(emu.cursor.col);
    erase_cells(emu, emu.cursor.row, col, col + usize::from(count));
}

/// EL: blanks the cursor's row from the cursor to the end (0), from the
/// start to the cursor (1) or all of it (2). Erasing to the end does nothing
/// while a wrap is pending. Other modes do nothing.
pub(crate) fn clear_line(emu: &mut Emulator, mode: u16) {
    let (row, col) = (emu.cursor.row, usize::from(emu.cursor.col));
    let cols = usize::from(emu.grid.cols());
    match mode {
        0 if emu.cursor.pending_wrap => {}
        0 => erase_cells(emu, row, col, cols),
        1 => erase_cells(emu, row, 0, col + 1),
        2 => erase_cells(emu, row, 0, cols),
        _ => {}
    }
}

/// ED: blanks the screen from the cursor to the end (0), from the start to
/// the cursor (1) or all of it (2). Other modes do nothing; erasing history
/// (3) has nothing to erase while there is none.
pub(crate) fn clear_screen(emu: &mut Emulator, mode: u16) {
    let (row, col) = (emu.cursor.row, usize::from(emu.cursor.col));
    let (rows, cols) = (emu.grid.rows(), usize::from(emu.grid.cols()));
    match mode {
        0 => {
            erase_cells(emu, row, col, cols);
            reset_rows(emu, row + 1, rows);
        }
        1 => {
            reset_rows(emu, 0, row);
            erase_cells(emu, row, 0, col + 1);
        }
        2 => reset_rows(emu, 0, rows),
        _ => {}
    }
}

/// Blanks columns `from..to` of row `row`, cut at the end of the row.
fn erase_cells(emu: &mut Emulator, row: u16, from: usize, to: usize) {
    let blank = blank(emu);
    let Some(line) = emu.grid.row_mut(row) else {
        return;
    };
    let to = to.min(line.cells.len());
    let Some(cells) = line.cells.get_mut(from..to) else {
        return;
    };
    cells.fill(blank);
    if to == line.cells.len() {
        line.wrapped = false;
    }
    let fixed = line.blank_orphans();
    emu.wrote(to - from + fixed);
}

/// Replaces rows `from..to` with blank rows.
fn reset_rows(emu: &mut Emulator, from: u16, to: u16) {
    let blank = blank(emu);
    for row in from..to {
        emu.grid.reset_row(row, &blank);
    }
    let rows = usize::from(to.saturating_sub(from));
    emu.wrote(rows * usize::from(emu.grid.cols()));
}

/// What erased cells become: a blank in the pen's background.
fn blank(emu: &Emulator) -> Cell {
    blank_with_bg(emu.pen.bg)
}

#[cfg(test)]
mod tests;
