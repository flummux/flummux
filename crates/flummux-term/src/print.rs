//! Printing characters: wrapping, wide characters and combining marks.

use flummux_protocol::{Cell, CellWidth, MAX_ZEROWIDTH};

use crate::cell::{clear_wide, printed, push_mark};
use crate::terminal::Emulator;
use crate::width::printable_width;
use crate::{charset, edit};

/// What a wide character becomes in a screen too narrow to hold it.
const TOO_WIDE: char = '?';

/// Prints `c` at the cursor. A control character prints nothing; a
/// zero-width one joins the cell before the cursor as a mark.
pub(crate) fn input(emu: &mut Emulator, c: char) {
    match printable_width(c) {
        None => {}
        Some(0) => add_mark(emu, c),
        Some(1) => print_narrow(emu, charset::map(emu, c)),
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
        .is_some_and(|cell| cell.width == CellWidth::WideSpacer)
    {
        col = col.saturating_sub(1);
    }
    if let Some(cell) = emu.grid.cell_mut(row, col) {
        push_mark(cell, mark);
    }
}

fn print_narrow(emu: &mut Emulator, c: char) {
    if emu.cursor.pending_wrap {
        wrap_line(emu);
    }
    make_room(emu, 1);
    write(emu, c, CellWidth::Normal);
    advance(emu);
}

/// Prints a two-column character. One that would not fit before the end of
/// the row leaves a blank there and goes on the next row.
fn print_wide(emu: &mut Emulator, c: char) {
    if emu.cursor.pending_wrap {
        wrap_line(emu);
    }
    make_room(emu, 2);
    if emu.cursor.col + 1 >= emu.grid.cols() {
        if !emu.dec.wrap {
            emu.cursor.pending_wrap = true;
            return;
        }
        write(emu, ' ', CellWidth::Normal);
        if let Some(row) = emu.grid.row_mut(emu.cursor.row) {
            row.leading_spacer = true;
        }
        wrap_line(emu);
    }
    write(emu, c, CellWidth::Wide);
    emu.cursor.col += 1;
    write(emu, ' ', CellWidth::WideSpacer);
    advance(emu);
}

/// In insert mode, makes room for a character `width` columns wide at the
/// cursor.
fn make_room(emu: &mut Emulator, width: usize) {
    if emu.insert {
        shift_tail(emu, width);
    }
}

/// Moves the cells from the cursor on right by `cells`, dropping those
/// pushed off the end of the row and blanking the cells it opens. A wide
/// character split by the move, at the cursor or at the end of the row, is
/// blanked whole, so what is printed next prints as on blanks. Nothing moves
/// unless at least one cell is left after the opened ones.
fn shift_tail(emu: &mut Emulator, cells: usize) {
    let col = usize::from(emu.cursor.col);
    if cells == 0 || col + cells >= usize::from(emu.grid.cols()) {
        return;
    }
    let Some(line) = emu.grid.row_mut(emu.cursor.row) else {
        return;
    };
    let Some(tail) = line.cells.get_mut(col..) else {
        return;
    };
    tail.rotate_right(cells);
    tail[..cells].fill(Cell::default());
    let moved = tail.len();
    line.unwrap();
    let fixed = line.blank_orphans();
    emu.wrote(moved + fixed);
}

/// REP: prints the last character that reached the printer `count` more
/// times, but never so many that printing would scroll. A combining mark
/// repeats at most as many times as a cell keeps marks ([`MAX_ZEROWIDTH`]).
pub(crate) fn repeat(emu: &mut Emulator, count: u16) {
    let Some(c) = emu.preceding else {
        return;
    };
    let count = usize::from(count);
    let width = match printable_width(c) {
        None => return,
        Some(0) => {
            for _ in 0..count.min(MAX_ZEROWIDTH) {
                add_mark(emu, c);
            }
            return;
        }
        Some(_) if emu.grid.cols() < 2 => 1,
        Some(width) => width,
    };
    let copies = count.min(cells_left(emu) / width);
    if emu.insert {
        emu.insert = false;
        insert_copies(emu, c, width, copies);
        emu.insert = true;
    } else {
        print_copies(emu, c, width, copies);
    }
}

/// Prints up to `copies` of `c`, stopping before one that would scroll.
fn print_copies(emu: &mut Emulator, c: char, width: usize, copies: usize) {
    for _ in 0..copies {
        if !fits(emu, width) {
            break;
        }
        input(emu, c);
    }
}

/// Prints `copies` of `c`, `width` columns each, as insert mode would, with
/// insert mode off. Each row's cells move once for all the copies that land
/// on it, instead of once per copy, so the work stays within a few screens of
/// cells. As when inserting one at a time, the copy that ends on the last
/// column, and a wide copy that has to wrap, move nothing.
fn insert_copies(emu: &mut Emulator, c: char, width: usize, mut copies: usize) {
    let cols = usize::from(emu.grid.cols());
    while copies > 0 && fits(emu, width) {
        if emu.cursor.pending_wrap {
            wrap_line(emu);
        }
        let col = usize::from(emu.cursor.col);
        let on_row = copies.min((cols - col) / width).max(1);
        let ends_at_edge = col + on_row * width == cols;
        shift_tail(emu, (on_row - usize::from(ends_at_edge)) * width);
        print_copies(emu, c, width, on_row);
        copies -= on_row;
    }
}

/// The last row printing can reach from the cursor without scrolling: the
/// bottom of the region if the cursor is above it, otherwise the bottom of
/// the screen.
fn last_reachable_row(emu: &Emulator) -> usize {
    let bottom = if emu.cursor.row < emu.region.bottom {
        emu.region.bottom
    } else {
        emu.grid.rows()
    };
    usize::from(bottom) - 1
}

/// The cells from the cursor to the end of the last row printing can reach
/// without scrolling, or none while a wrap is pending.
fn cells_left(emu: &Emulator) -> usize {
    if emu.cursor.pending_wrap {
        return 0;
    }
    let cols = usize::from(emu.grid.cols());
    let (row, col) = (usize::from(emu.cursor.row), usize::from(emu.cursor.col));
    (cols - col) + (last_reachable_row(emu) - row) * cols
}

/// Whether a character `width` columns wide prints without scrolling.
fn fits(emu: &Emulator, width: usize) -> bool {
    let row = usize::from(emu.cursor.row);
    let on_last_row = row >= last_reachable_row(emu);
    if emu.cursor.pending_wrap {
        return !on_last_row;
    }
    usize::from(emu.cursor.col) + width <= usize::from(emu.grid.cols()) || !on_last_row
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
/// of the region, and marks the row it leaves as wrapped onto the next. With
/// wrap mode off it does nothing.
pub(crate) fn wrap_line(emu: &mut Emulator) {
    if !emu.dec.wrap {
        return;
    }
    if let Some(row) = emu.grid.row_mut(emu.cursor.row) {
        row.wrapped = true;
    }
    if emu.cursor.row + 1 >= emu.region.bottom {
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
fn write(emu: &mut Emulator, c: char, width: CellWidth) {
    let (row, col) = (emu.cursor.row, emu.cursor.col);
    let last = emu.grid.cols() - 1;
    let old = emu
        .grid
        .cell(row, col)
        .map_or(CellWidth::Normal, |cell| cell.width);
    let cell = printed(c, width, &emu.pen);
    let Some(line) = emu.grid.row_mut(row) else {
        return;
    };
    let col = usize::from(col);
    match old {
        CellWidth::Wide if col < usize::from(last) => {
            if let Some(spacer) = line.cells.get_mut(col + 1) {
                spacer.width = CellWidth::Normal;
            }
        }
        CellWidth::Wide | CellWidth::WideSpacer if col > 0 => {
            if let Some(wide) = line.cells.get_mut(col - 1) {
                clear_wide(wide);
            }
        }
        _ => {}
    }
    if col == usize::from(last) {
        line.unwrap();
    }
    if let Some(target) = line.cells.get_mut(col) {
        *target = cell;
    }
    emu.wrote(1);
    if old != CellWidth::Normal && col <= 1 {
        drop_padding_above(emu, row);
    }
}

/// The row above `row` no longer ends in padding for a wide character,
/// as the one starting `row` has just been written over. Above the top
/// row of the primary screen is the newest line of history.
fn drop_padding_above(emu: &mut Emulator, row: u16) {
    let above = match row.checked_sub(1) {
        Some(above) => emu.grid.row_mut(above),
        None if emu.modes.alt_screen => None,
        None => emu.history.rows.back_mut(),
    };
    if let Some(above) = above {
        above.leading_spacer = false;
    }
}

#[cfg(test)]
mod tests;
