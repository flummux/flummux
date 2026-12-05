//! Changing the width: the primary screen and its history reflow as one
//! text, the alternate screen is cut or padded.
//!
//! The lines are walked from the oldest line of history down to the bottom
//! of the screen. A line's `below` is its distance from the bottom row, so
//! the cursor's line is `rows - 1 - cursor row`, and the view's offset is
//! compared against it the same way.

use std::collections::VecDeque;
use std::mem;

use flummux_protocol::CellWidth;

use super::{Screen, Slot, row, slots};
use crate::print::TOO_WIDE;
use crate::terminal::CursorState;

/// The cursor while lines move: its row can go above the screen, and its
/// column past the last one.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Point {
    row: i64,
    col: usize,
    pending_wrap: bool,
}

/// What a width change works on.
#[derive(Clone, Copy)]
struct Width {
    cols: usize,
    rows: usize,
    reflow: bool,
    cursor: Point,
    offset: usize,
    /// The most lines of history kept.
    limit: usize,
    /// The cursor was on a fragment carried onto the next line, and has
    /// moved onto that line already.
    cursor_carried: bool,
}

impl Width {
    /// How far the cursor's line is from the bottom row.
    fn cursor_below(&self) -> i64 {
        to_i64(self.rows) - self.cursor.row - 1
    }

    /// Whether the line `below` rows from the bottom is the cursor's.
    fn is_cursor_line(&self, below: usize) -> bool {
        to_i64(below) == self.cursor_below()
    }

    /// Whether the line `below` rows from the bottom is under the cursor.
    fn is_under_cursor(&self, below: usize) -> bool {
        to_i64(below) < self.cursor_below()
    }

    /// A wrap pending at the last column becomes a column past it, so the
    /// cursor moves with what it would print next.
    fn take_pending_wrap(&mut self) {
        if self.cursor.pending_wrap && self.reflow {
            self.cursor.pending_wrap = false;
            self.cursor.col += 1;
        }
    }

    /// `point` moved back `cells` cells across row ends, kept on screen.
    fn back(&self, point: Point, cells: usize) -> Point {
        let cols = self.cols;
        let rows_up = (cells + cols - 1).saturating_sub(point.col) / cols;
        let moved = Point {
            row: point.row - to_i64(rows_up),
            col: (cols + point.col - cells % cols) % cols,
            ..point
        };
        self.clamp(moved)
    }

    /// `point` kept on screen: above it goes to the top left, below it to
    /// the bottom right.
    fn clamp(&self, point: Point) -> Point {
        let last_col = self.cols - 1;
        let last_row = to_i64(self.rows) - 1;
        if point.row < 0 {
            Point {
                row: 0,
                col: 0,
                ..point
            }
        } else if point.row > last_row {
            Point {
                row: last_row,
                col: last_col,
                ..point
            }
        } else {
            Point {
                col: point.col.min(last_col),
                ..point
            }
        }
    }
}

fn to_i64(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// Changes `screen` to `cols` columns.
pub(super) fn resize(screen: &mut Screen<'_>, cols: u16) {
    let rows = usize::from(screen.grid.rows());
    let old_cols = usize::from(screen.grid.cols());
    let (mut state, lines) = prepare(screen, cols);
    let lines = if state.cols > old_cols {
        grow(&mut state, lines)
    } else {
        shrink(&mut state, lines)
    };
    let history_len = lines.len() - rows;
    let mut lines = lines.into_iter().map(row);
    screen.history.refill(lines.by_ref().take(history_len));
    screen.history.set_offset(state.offset);
    screen.grid.set_rows(lines.collect(), cols);
    *screen.cursor = cursor_state(state.cursor);
    let last_col = cols - 1;
    screen.saved.col = screen.saved.col.min(last_col);
}

/// Takes `screen`'s history and grid as lines of slots, with what changing
/// them to `cols` columns works on. Below two columns, wide characters
/// become `?` first (X2) and the cursor moves with them.
fn prepare(screen: &mut Screen<'_>, cols: u16) -> (Width, Vec<Vec<Slot>>) {
    let rows = usize::from(screen.grid.rows());
    let mut lines: Vec<Vec<Slot>> = screen
        .history
        .take_newest(screen.history.len(), screen.grid.cols())
        .map(slots)
        .collect();
    lines.extend(screen.grid.take_rows().into_iter().map(slots));
    let mut cursor_col = usize::from(screen.cursor.col);
    if cols < 2 {
        let cursor_line = lines.len() - rows + usize::from(screen.cursor.row);
        for (index, line) in lines.iter_mut().enumerate() {
            let spacers = narrow_wide_chars(line, cursor_col);
            if index == cursor_line {
                cursor_col -= spacers;
            }
        }
    }
    let state = Width {
        cols: usize::from(cols),
        rows,
        reflow: screen.reflow,
        cursor: Point {
            row: i64::from(screen.cursor.row),
            col: cursor_col,
            pending_wrap: screen.cursor.pending_wrap,
        },
        offset: screen.history.offset(),
        limit: screen.history.limit(),
        cursor_carried: false,
    };
    (state, lines)
}

fn cursor_state(point: Point) -> CursorState {
    CursorState {
        row: u16::try_from(point.row.max(0)).unwrap_or(u16::MAX),
        col: u16::try_from(point.col).unwrap_or(u16::MAX),
        pending_wrap: point.pending_wrap,
    }
}

/// Turns each wide character of `line` into a one-column `?`, as one
/// printed into a single column becomes (X2). Its spacer goes, and what the
/// spacer carried moves onto the `?`. Returns how many spacers went at or
/// before column `col`, so a cursor on a spacer lands on its `?`.
fn narrow_wide_chars(line: &mut Vec<Slot>, col: usize) -> usize {
    let mut narrowed: Vec<Slot> = Vec::with_capacity(line.len());
    let mut up_to_col = 0;
    for (at, mut slot) in line.drain(..).enumerate() {
        match slot.cell.width {
            CellWidth::WideSpacer => {
                if at <= col {
                    up_to_col += 1;
                }
                if let Some(wide) = narrowed.last_mut() {
                    wide.wrap |= slot.wrap;
                    wide.padding |= slot.padding;
                }
            }
            CellWidth::Wide => {
                make_too_wide(&mut slot);
                narrowed.push(slot);
            }
            CellWidth::Normal => narrowed.push(slot),
        }
    }
    *line = narrowed;
    up_to_col
}

/// Turns `slot`'s wide character into a one-column `?` (X2).
fn make_too_wide(slot: &mut Slot) {
    slot.cell.ch = TOO_WIDE;
    slot.cell.width = CellWidth::Normal;
}

/// Whether every slot of `line` is empty.
fn is_clear(line: &[Slot]) -> bool {
    line.iter().all(Slot::is_empty)
}

/// Whether `line` continues on the next and has room to take some of it.
fn takes_more(state: &Width, line: &[Slot]) -> bool {
    state.reflow
        && !line.is_empty()
        && line.len() < state.cols
        && line.last().is_some_and(|s| s.wrap)
}

/// Widens `lines`, pulling the start of each wrapped continuation up onto
/// the line before it.
fn grow(state: &mut Width, lines: Vec<Vec<Slot>>) -> Vec<Vec<Slot>> {
    state.take_pending_wrap();
    let count = lines.len();
    let mut out: Vec<Vec<Slot>> = Vec::with_capacity(count);
    let mut cursor_rows_up = 0;
    for (index, mut line) in lines.into_iter().enumerate() {
        let below = count - 1 - index;
        let Some(prev) = out.last_mut().filter(|prev| takes_more(state, prev)) else {
            out.push(line);
            continue;
        };
        let moved = join(state, prev, &mut line);
        let keep = if state.reflow && state.is_cursor_line(below) {
            match cursor_joined(state, moved, &line) {
                Some(up) => {
                    cursor_rows_up += up;
                    true
                }
                None => false,
            }
        } else if is_clear(&line) {
            line_gone(state, below);
            false
        } else {
            true
        };
        if keep {
            if let Some(last) = out.last_mut().and_then(|prev| prev.last_mut()) {
                last.wrap = true;
            }
            out.push(line);
        }
    }
    fill_screen(state, &mut out);
    if cursor_rows_up != 0 {
        pull_down(state, &mut out, cursor_rows_up);
    }
    for line in &mut out {
        if line.len() < state.cols {
            line.resize_with(state.cols, Slot::default);
        }
    }
    state.offset = state.offset.min(out.len() - state.rows);
    out
}

/// Moves as much of the start of `line` onto the end of `prev` as fits,
/// dropping the padding `prev` ended with. A wide character that would be
/// cut stays on `line` and `prev` gets padding instead. Returns the cells
/// of room `prev` had, less any padding added.
fn join(state: &Width, prev: &mut Vec<Slot>, line: &mut Vec<Slot>) -> usize {
    if let Some(last) = prev.last_mut() {
        last.wrap = false;
    }
    if prev.last().is_some_and(|s| s.padding) {
        prev.pop();
    }
    let mut room = state.cols - prev.len();
    let taken = line.len().min(room);
    if taken == 0 {
        return room;
    }
    let mut cells = if line[taken - 1].is_wide() {
        room -= 1;
        let mut cells: Vec<Slot> = line.drain(..taken - 1).collect();
        cells.push(Slot::padding());
        cells
    } else {
        line.drain(..taken).collect()
    };
    prev.append(&mut cells);
    room
}

/// Moves the cursor back by the `moved` cells its line gave to the line
/// above. Returns how many rows up that took it, or `None` when its line
/// is now empty and goes.
fn cursor_joined(state: &mut Width, moved: usize, line: &[Slot]) -> Option<usize> {
    let mut target = state.back(state.cursor, moved);
    if target.col == 0 && is_clear(line) {
        state.cursor.pending_wrap = true;
        target = state.back(target, 1);
    }
    state.cursor.col = target.col;
    let up = state.cursor.row - target.row;
    if up != 0 && is_clear(line) {
        return None;
    }
    Some(usize::try_from(up).unwrap_or(0))
}

/// A line emptied by a join goes: the view and a cursor under it move
/// with the lines above.
fn line_gone(state: &mut Width, below: usize) {
    if below < state.offset {
        state.offset = state.offset.saturating_sub(1);
    }
    if state.is_under_cursor(below) {
        state.cursor.row += 1;
    }
}

/// Pads `out` with blank lines at the bottom until it fills the screen,
/// moving the cursor up with its line.
fn fill_screen(state: &mut Width, out: &mut Vec<Vec<Slot>>) {
    if out.len() < state.rows {
        let short = out.len().abs_diff(state.rows);
        state.cursor.row = (state.cursor.row - to_i64(short)).max(0);
        out.resize_with(state.rows, || vec![Slot::default(); state.cols]);
    }
}

/// The cursor's line rose `up` rows in the join. Blank lines under the
/// cursor are dropped so that it stays on its screen row, with lines of
/// history coming down above; where there are none to drop, the cursor
/// moves up instead (X16: lines with content are never dropped).
fn pull_down(state: &mut Width, out: &mut Vec<Vec<Slot>>, up: usize) {
    let under = usize::try_from(state.cursor_below()).unwrap_or(0);
    let blank_tail = out.iter().rev().take_while(|line| is_clear(line)).count();
    let droppable = under.min(out.len() - state.rows).min(blank_tail);
    let kept = up.saturating_sub(droppable);
    out.truncate(out.len() + kept - up);
    state.cursor.row = (state.cursor.row - to_i64(kept)).max(0);
}

/// Narrows `lines`, moving what no longer fits onto the next line when it
/// continues there and onto a new line otherwise. The oldest lines, whose
/// rows the history limit would all drop, are skipped rather than split.
fn shrink(state: &mut Width, lines: Vec<Vec<Slot>>) -> Vec<Vec<Slot>> {
    let first = first_kept(state, &lines);
    shrink_from(state, lines, first)
}

/// Narrows `lines` from line `first` on, as [`shrink`] does; the lines
/// before it are dropped unsplit.
fn shrink_from(state: &mut Width, lines: Vec<Vec<Slot>>, first: usize) -> Vec<Vec<Slot>> {
    state.take_pending_wrap();
    let count = lines.len();
    let mut out: Vec<Vec<Slot>> = Vec::with_capacity(count - first);
    let mut carried: Option<Vec<Slot>> = None;
    for (index, mut line) in lines.into_iter().enumerate().skip(first) {
        let below = count - 1 - index;
        if let Some(mut front) = carried.take() {
            if state.is_cursor_line(below) && !mem::take(&mut state.cursor_carried) {
                state.cursor.col += front.len();
            }
            front.append(&mut line);
            line = front;
        }
        carried = split(state, &mut out, line, below);
    }
    let keep = state.rows + (out.len() - state.rows).min(state.limit);
    out.drain(..out.len() - keep);
    state.offset = state.offset.min(out.len() - state.rows);
    settle_cursor(state, &out);
    out
}

/// The first line narrowing has to split: the newest line that is not
/// under the cursor's, that the line before it does not continue onto,
/// and from which on the cells shown are sure to fill the `rows + limit`
/// rows kept, so every row of the lines before it would be dropped. 0
/// when no line qualifies, or when the screen does not reflow.
fn first_kept(state: &Width, lines: &[Vec<Slot>]) -> usize {
    if !state.reflow {
        return 0;
    }
    let needed = state
        .rows
        .saturating_add(state.limit)
        .saturating_sub(1)
        .saturating_mul(state.cols);
    let mut shown = 0;
    for (above, pair) in lines.windows(2).enumerate().rev() {
        if shown <= needed {
            shown += pair[1].iter().filter(|s| s.shows()).count();
        }
        let below = lines.len() - 2 - above;
        if shown > needed && !state.is_under_cursor(below) && ends_line(&pair[0]) {
            return above + 1;
        }
    }
    0
}

/// Whether `line` ends where it does: its last cell with content neither
/// wraps nor is padding, so nothing of it is carried onto the next line.
fn ends_line(line: &[Slot]) -> bool {
    line.iter()
        .rev()
        .find(|s| !s.is_empty())
        .is_some_and(|s| !s.wrap && !s.padding)
}

/// Splits `line` into lines of the new width, pushing them to `out`.
/// Returns what is carried to the start of the next line.
fn split(
    state: &mut Width,
    out: &mut Vec<Vec<Slot>>,
    line: Vec<Slot>,
    below: usize,
) -> Option<Vec<Slot>> {
    let mut rest = VecDeque::from(line);
    loop {
        let mut line = cut(&mut rest, state.cols);
        let cursor_past = state.is_cursor_line(below) && state.cursor.col > state.cols;
        if !state.reflow || (rest.is_empty() && !cursor_past) {
            out.push(line);
            return None;
        }
        let last = state.cols - 1;
        let mut kept = state.cols;
        if line.len() >= state.cols && line[last].is_wide() {
            if state.cols < 2 {
                make_too_wide(&mut line[last]);
            } else {
                rest.push_front(mem::replace(&mut line[last], Slot::padding()));
                kept = last;
            }
        }
        if rest.back().is_some_and(|s| s.padding) {
            if rest.len() == 1 {
                line[last].wrap = true;
                out.push(line);
                return None;
            }
            rest.pop_back();
            if let Some(end) = rest.back_mut() {
                end.wrap = true;
            }
        }
        if let Some(end) = line.last_mut() {
            end.wrap = true;
        }
        out.push(line);
        if below >= 1 && rest.len() < state.cols && rest.back().is_some_and(|s| s.wrap) {
            if let Some(end) = rest.back_mut() {
                end.wrap = false;
            }
            carry_cursor(state, below, kept);
            return Some(rest.into());
        }
        new_line_under(state, below, kept);
        rest.resize_with(state.cols.max(rest.len()), Slot::default);
    }
}

/// A line was added at `below`, after the `kept` cells left on it: a
/// cursor on or under it rises with the lines above it, or moves onto the
/// new line when it is past them, and a view that shows it moves back with
/// it.
fn new_line_under(state: &mut Width, below: usize, kept: usize) {
    let on_line = state.is_cursor_line(below);
    if (on_line && state.cursor.col < kept) || state.is_under_cursor(below) {
        state.cursor.row = (state.cursor.row - 1).max(0);
    }
    if on_line && state.cursor.col >= kept {
        state.cursor.col -= kept;
    }
    if below < state.offset {
        state.offset += 1;
    }
}

/// The cells after the `kept` ones left on line `below` were carried to
/// the start of the next line: a cursor on them goes with them.
fn carry_cursor(state: &mut Width, below: usize, kept: usize) {
    if state.is_cursor_line(below) && state.cursor.col >= kept {
        state.cursor.row += 1;
        state.cursor.col -= kept;
        state.cursor_carried = true;
    }
}

/// Takes the first `cols` cells of `rest`, and drops the empty cells left
/// at its end. Each cell is moved once, however many times a line is cut.
fn cut(rest: &mut VecDeque<Slot>, cols: usize) -> Vec<Slot> {
    let line = rest.drain(..cols.min(rest.len())).collect();
    while rest.back().is_some_and(Slot::is_empty) {
        rest.pop_back();
    }
    line
}

/// Puts the cursor back on the screen after narrowing: a cursor just past
/// the last column of a line that does not wrap waits there to wrap.
fn settle_cursor(state: &mut Width, out: &[Vec<Slot>]) {
    let cols = state.cols;
    if !state.reflow {
        state.cursor.col = state.cursor.col.min(cols - 1);
        return;
    }
    let top = out.len() - state.rows;
    let row = top + usize::try_from(state.cursor.row.max(0)).unwrap_or(0);
    let wraps = out
        .get(row)
        .and_then(|l| l.get(cols - 1))
        .is_some_and(|s| s.wrap);
    if state.cursor.col == cols && !wraps {
        state.cursor.pending_wrap = true;
        state.cursor.col -= 1;
    } else {
        state.cursor = state.clamp(state.cursor);
    }
}

#[cfg(test)]
mod tests;
