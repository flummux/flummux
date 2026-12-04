//! Cursor motion and tab stops.
//!
//! Moves are clamped to the screen, and every move but a tab cancels a
//! pending wrap. Tab counts are clamped to the columns before looping.

use crate::terminal::{CursorState, Emulator};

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

/// Moves to (`row`, `col`), clamped to the screen.
pub(crate) fn goto(emu: &mut Emulator, row: usize, col: usize) {
    let clamp = |n: usize, len: u16| u16::try_from(n).map_or(len - 1, |n| n.min(len - 1));
    emu.cursor = CursorState {
        row: clamp(row, emu.grid.rows()),
        col: clamp(col, emu.grid.cols()),
        pending_wrap: false,
    };
}

/// The cursor's (row, column).
fn position(emu: &Emulator) -> (usize, usize) {
    (usize::from(emu.cursor.row), usize::from(emu.cursor.col))
}

/// CUU: `count` rows up.
pub(crate) fn up(emu: &mut Emulator, count: u16) {
    let (row, col) = position(emu);
    goto(emu, row.saturating_sub(usize::from(count)), col);
}

/// CUD and VPR: `count` rows down.
pub(crate) fn down(emu: &mut Emulator, count: u16) {
    let (row, col) = position(emu);
    goto(emu, row + usize::from(count), col);
}

/// CUF and HPR: `count` columns right.
pub(crate) fn forward(emu: &mut Emulator, count: u16) {
    let (row, col) = position(emu);
    goto(emu, row, col + usize::from(count));
}

/// CUB: `count` columns left.
pub(crate) fn backward(emu: &mut Emulator, count: u16) {
    let (row, col) = position(emu);
    goto(emu, row, col.saturating_sub(usize::from(count)));
}

/// CNL: to the first column, `count` rows down.
pub(crate) fn next_line(emu: &mut Emulator, count: u16) {
    let (row, _) = position(emu);
    goto(emu, row + usize::from(count), 0);
}

/// CPL: to the first column, `count` rows up.
pub(crate) fn previous_line(emu: &mut Emulator, count: u16) {
    let (row, _) = position(emu);
    goto(emu, row.saturating_sub(usize::from(count)), 0);
}

/// CHA and HPA: to column `col` of the cursor's row.
pub(crate) fn to_col(emu: &mut Emulator, col: u16) {
    let (row, _) = position(emu);
    goto(emu, row, usize::from(col));
}

/// VPA: to row `row`, keeping the column.
pub(crate) fn to_row(emu: &mut Emulator, row: u16) {
    let (_, col) = position(emu);
    goto(emu, usize::from(row), col);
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
        emu.wrote(1);
    }
    emu.cursor.col = next_stop(emu, col);
}

/// CHT: `count` tab stops right, stopping at the last column. Unlike HT it
/// marks no cell and keeps a pending wrap.
pub(crate) fn forward_tabs(emu: &mut Emulator, count: u16) {
    let last = emu.grid.cols() - 1;
    for _ in 0..count.min(emu.grid.cols()) {
        if emu.cursor.col == last {
            break;
        }
        emu.cursor.col = next_stop(emu, emu.cursor.col);
    }
}

/// CBT: `count` tab stops left. With no stop to the left the cursor stays
/// where it is. A pending wrap is kept.
pub(crate) fn backward_tabs(emu: &mut Emulator, count: u16) {
    for _ in 0..count.min(emu.grid.cols()) {
        let col = emu.cursor.col;
        match (0..col).rev().find(|&c| is_stop(emu, c)) {
            Some(stop) => emu.cursor.col = stop,
            None => break,
        }
    }
}

/// HTS: makes the cursor's column a tab stop.
pub(crate) fn set_tab_stop(emu: &mut Emulator) {
    if let Some(stop) = emu.tabs.get_mut(usize::from(emu.cursor.col)) {
        *stop = true;
    }
}

/// TBC: clears the cursor column's tab stop (0) or every stop (3). Other
/// modes do nothing.
pub(crate) fn clear_tab_stops(emu: &mut Emulator, mode: u16) {
    match mode {
        0 => {
            if let Some(stop) = emu.tabs.get_mut(usize::from(emu.cursor.col)) {
                *stop = false;
            }
        }
        3 => emu.tabs.fill(false),
        _ => {}
    }
}

/// The first tab stop right of `col`, or the last column if there is none.
fn next_stop(emu: &Emulator, col: u16) -> u16 {
    let last = emu.grid.cols() - 1;
    (col + 1..last).find(|&c| is_stop(emu, c)).unwrap_or(last)
}

fn is_stop(emu: &Emulator, col: u16) -> bool {
    emu.tabs.get(usize::from(col)).copied().unwrap_or(false)
}
