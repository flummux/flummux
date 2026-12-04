//! Line feeds, scrolling, erasing, and inserting and deleting cells and
//! rows.
//!
//! Every count is clamped to the screen before any work is done, so a
//! sequence costs at most a screen's worth of cell writes. Erased cells take
//! the pen's background. An edit that cuts a wide character in half blanks
//! the other half.

use flummux_protocol::Cell;

use crate::cell::blank_with_bg;
use crate::cursor;
use crate::terminal::{Emulator, Region};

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

/// SU, and the scroll of a line feed: moves the scroll region's rows up by
/// `lines`, filling the bottom with blank rows in the pen's background.
pub(crate) fn scroll_up(emu: &mut Emulator, lines: u16) {
    scroll_region(emu, lines, true);
}

/// SD, and the scroll of a reverse index: moves the scroll region's rows
/// down by `lines`, filling the top with blank rows in the pen's
/// background.
pub(crate) fn scroll_down(emu: &mut Emulator, lines: u16) {
    scroll_region(emu, lines, false);
}

/// Scrolls the region by `lines`, at most its height, up or down.
fn scroll_region(emu: &mut Emulator, lines: u16, up: bool) {
    let region = emu.region;
    let lines = lines.min(region.bottom - region.top);
    if up {
        lift(emu, region.top, region.bottom, lines);
    } else {
        lower(emu, region.top, region.bottom, lines);
    }
    emu.wrote(usize::from(lines) * usize::from(emu.grid.cols()));
}

/// Moves rows `top..bottom` up by `lines`, filling the bottom with blank
/// rows in the pen's background. On the primary screen, rows moved off the
/// top row go to history, whatever the region's bottom.
fn lift(emu: &mut Emulator, top: u16, bottom: u16, lines: u16) {
    let blank = blank(emu);
    if top == 0 && !emu.modes.alt_screen {
        let history = &mut emu.history;
        emu.grid
            .scroll_up(top, bottom, lines, &blank, |row| history.push(row));
    } else {
        emu.grid.scroll_up(top, bottom, lines, &blank, drop);
        cut_wrap(emu, top);
    }
}

/// Moves rows `top..bottom` down by `lines`, dropping the bottom ones and
/// filling the top with blank rows in the pen's background.
fn lower(emu: &mut Emulator, top: u16, bottom: u16, lines: u16) {
    let blank = blank(emu);
    emu.grid.scroll_down(top, bottom, lines, &blank);
    if lines == 0 {
        return;
    }
    let bottom = bottom.min(emu.grid.rows());
    let first_dropped = if lines < bottom.saturating_sub(top) {
        bottom
    } else {
        top
    };
    cut_wrap(emu, first_dropped);
}

/// X17: the line now above `row` lost the row it wrapped onto, so it no
/// longer wraps, and a later, unrelated row never joins it on a resize.
fn cut_wrap(emu: &mut Emulator, row: u16) {
    if let Some(line) = emu.line_before(row) {
        line.clear_wraps();
    }
}

/// RI: one row up, scrolling the region down when the cursor is on its top
/// row. A pending wrap stays pending.
pub(crate) fn reverse_index(emu: &mut Emulator) {
    if emu.cursor.row == emu.region.top {
        scroll_down(emu, 1);
    } else {
        emu.cursor.row = emu.cursor.row.saturating_sub(1);
    }
}

/// DECSTBM: sets the scroll region to rows `top` to `bottom`, counted from
/// 1 and inclusive, and homes the cursor. A missing bottom is the last row,
/// and one past the screen is cut to it. A region that does not span at
/// least two rows is ignored.
pub(crate) fn set_region(emu: &mut Emulator, top: usize, bottom: Option<usize>) {
    let rows = usize::from(emu.grid.rows());
    let bottom = bottom.unwrap_or(rows);
    if top >= bottom {
        return;
    }
    let clamp = |row: usize| u16::try_from(row.min(rows)).unwrap_or(emu.grid.rows());
    emu.region = Region {
        top: clamp(top.saturating_sub(1)),
        bottom: clamp(bottom),
    };
    cursor::goto_origin(emu, 0, 0);
}

/// DECALN: fills the screen with `E` in the default colours, resets the
/// scroll region to the whole screen and homes the cursor. Origin mode is
/// left as it is.
pub(crate) fn align_test(emu: &mut Emulator) {
    let fill = Cell {
        ch: 'E',
        ..Cell::default()
    };
    for row in 0..emu.grid.rows() {
        emu.grid.reset_row(row, &fill);
    }
    emu.wrote(usize::from(emu.grid.rows()) * usize::from(emu.grid.cols()));
    emu.region = Region::full(emu.grid.rows());
    cursor::goto_origin(emu, 0, 0);
}

/// DECCOLM: resets the scroll region, homes the cursor and clears the
/// screen. The width stays as it is.
pub(crate) fn column_mode(emu: &mut Emulator) {
    set_region(emu, 1, None);
    reset_rows(emu, 0, emu.grid.rows());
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
    if insert {
        lower(emu, row, region.bottom, lines);
    } else {
        lift(emu, row, region.bottom, lines);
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
    line.shift_ends(col, count, insert);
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
/// the cursor (1) or all of it (2), or drops the primary screen's history
/// (3). Other modes do nothing.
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
        2 => {
            if !emu.modes.alt_screen {
                lift(emu, 0, rows, in_use(emu));
            }
            reset_rows(emu, 0, rows);
        }
        3 if !emu.modes.alt_screen => emu.history.clear(),
        _ => {}
    }
}

/// The rows ED 2 moves into history on the primary screen: those from the
/// top down to the last that is not blank. With no history yet, at least
/// the top row goes, even when the whole screen is blank.
fn in_use(emu: &Emulator) -> u16 {
    let rows = emu.grid.rows_in_use();
    if emu.history.len() == 0 {
        rows.max(1)
    } else {
        rows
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
    line.clear_ends(from, to);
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
