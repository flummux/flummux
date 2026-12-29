//! Changing the width: the primary screen and its history reflow as one
//! text, the alternate screen is cut or padded. Widening moves a cursor
//! waiting to wrap to the column after the character it is on, on both
//! screens (X30). It goes on waiting where that character ends a full row:
//! on a line rejoined to exactly the new width, or after a wide character
//! that fills two columns (X2). Narrowing leaves a cursor past the new last
//! column waiting there on both. A cursor that printed in the last column
//! with wrap mode off is on that character, not after it, and stays on it.
//!
//! The lines are walked from the oldest line of history down to the bottom
//! of the screen. A line's `below` is its distance from the bottom row, so
//! the cursor's line is `rows - 1 - cursor row`. When widening joins the
//! cursor's line onto the newest line of history, the cursor follows its
//! character there and that line comes back onto the screen (X27). A view
//! scrolled back keeps the row holding the first cell of its top row on
//! top, as far as the history allows (X26). The saved cursor goes with its
//! character too, or to the top left when that left the screen (X50); it
//! never changes where lines go. On the alternate screen, which is cut, it
//! keeps its row and stops at the last column. Lines in history when the
//! screen was last cleared stay there: blank rows at the bottom make up for
//! the rows a join frees (X39). Narrowing puts the rows it adds on the blank
//! rows under the cursor, and only then pushes text into history that was on
//! the screen at the wider width (X46), but none of that from the cursor's
//! own line while a row under the cursor can go instead (X53). What it
//! takes that way is lent: the history remembers how many rows, with text
//! or not, and which cell was the first on the screen, and widening puts
//! the screen back from that (X52).
//!
//! In one column a wide character is a cell with no spacer after it. The
//! spacer comes back when the screen widens (X2).

use std::collections::VecDeque;
use std::{iter, mem};

use flummux_protocol::CellWidth;

use super::{Screen, Slot, row, slots};
use crate::cell::spacer_after;
use crate::grid::Lent;
use crate::terminal::CursorState;
use mark::Mark;
use room::{blank_under_cursor, bring_home, fill_screen, make_room, pull_down};

mod mark;
mod room;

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
    /// The view's new offset, once the lines have moved.
    offset: usize,
    /// The first cell of the view's top row (X26), or `None` when the view
    /// is on the live screen.
    top: Option<Mark>,
    /// The cell of the saved cursor (X50), or the one after it when a wrap
    /// is pending, but for a cursor that is on its character
    /// ([`CursorState::on_char`]). `None` when nothing was saved.
    saved: Option<Mark>,
    /// The new saved cursor, once the lines have moved.
    restored: Option<CursorState>,
    /// The first cell that belongs on the screen at the width it had before
    /// it was narrowed: all before it was in history then (X52).
    home: Mark,
    /// What narrowing took from the screen (X52).
    lent: Lent,
    /// The most lines of history kept.
    limit: usize,
    /// The input line after the settled ones: the first that may come onto
    /// the screen (X39). No line joins across it, as a clear ends the wrap
    /// there (X36).
    settled: usize,
    /// The output row line `settled` begins, 0 until it is reached.
    floor: usize,
    /// The cursor was on a fragment carried onto the next line, and has
    /// moved onto that line already.
    cursor_carried: bool,
}

impl Width {
    /// Input line `index` is next, and its first row will be output row
    /// `row`: that is the floor when the lines before it are the settled
    /// ones.
    fn settled_reached(&mut self, index: usize, row: usize) {
        if index == self.settled {
            self.floor = row;
        }
    }

    /// The cells followed while lines move.
    fn marks(&mut self) -> impl Iterator<Item = &mut Mark> {
        let home = iter::once(&mut self.home);
        self.top.iter_mut().chain(&mut self.saved).chain(home)
    }

    /// Sets the new offset once the lines are `out_len` rows, after the
    /// oldest `drained` went: the row holding the view's top cell is on
    /// top, the oldest row kept when that row went, or the live screen when
    /// too few rows are left under it. A view at the live bottom stays
    /// there. Sets the new saved cursor too: in the cell it was followed to,
    /// or at the top left when that is not on the screen. Just past the last
    /// column it waits there to wrap, on blank space too; further right it
    /// only stops there. Sets how many of the lines in history belong on the
    /// screen (X52): all of them when the oldest that did was dropped.
    fn settle_marks(&mut self, out_len: usize, drained: usize) {
        let history_len = out_len - self.rows;
        self.offset = self.top.map_or(0, |top| {
            let row = top.output_cell().map_or(0, |(row, _)| row);
            history_len.saturating_sub(row.saturating_sub(drained))
        });
        self.restored = self.saved.map(|saved| {
            let on_screen = saved.output_cell().and_then(|(row, col)| {
                let row = row.checked_sub(drained + history_len)?;
                Some((row.min(self.rows - 1), col))
            });
            on_screen.map_or_else(CursorState::default, |(row, col)| CursorState {
                row: to_u16(row),
                col: to_u16(col.min(self.cols - 1)),
                pending_wrap: col == self.cols,
                ..CursorState::default()
            })
        });
        let (row, col) = self.home.output_cell().unwrap_or_default();
        self.lent.lines = history_len.saturating_sub(row.saturating_sub(drained));
        self.lent.col = col;
    }

    /// The output row holding the first cell that belongs on the screen.
    fn home_row(&self) -> usize {
        self.home.output_cell().map_or(0, |(row, _)| row)
    }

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
        if self.cursor.pending_wrap {
            self.cursor.pending_wrap = false;
            self.cursor.col += 1;
        }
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

/// Changes `screen` to `cols` columns. `top` is the line at the top of the
/// view, counted from the oldest line of history, or `None` when the view
/// is on the live screen.
pub(super) fn resize(screen: &mut Screen<'_>, cols: u16, top: Option<usize>) {
    let rows = usize::from(screen.grid.rows());
    let old_cols = usize::from(screen.grid.cols());
    let (mut state, lines) = prepare(screen, cols, top);
    let lines = if state.cols > old_cols {
        grow(&mut state, lines)
    } else {
        shrink(&mut state, lines)
    };
    let history_len = lines.len() - rows;
    let mut lines = lines.into_iter().map(row);
    screen.history.refill(lines.by_ref().take(history_len));
    screen.history.set_offset(state.offset);
    screen.history.settle(state.floor);
    screen.history.lend(state.lent);
    screen.grid.set_rows(lines.collect(), cols);
    *screen.cursor = cursor_state(state.cursor);
    *screen.saved = state.restored;
}

/// Takes `screen`'s history and grid as lines of slots, with what changing
/// them to `cols` columns works on, the view's top on line `top`. On the way
/// to one column wide characters lose their spacers first, and on the way
/// from it they get them back (X2). The cursors stay on their characters, and
/// one waiting to wrap after a wide character waits after its spacer.
///
/// Narrowing pushes lines that were on the screen at the wider width into
/// history only once it has taken every blank row under the cursor, and
/// widening leaves none under such lines ([`bring_home`]). Where there are both
/// all the same, the program has freed the rows since, so before a narrower
/// width the screen as it is becomes what belongs on the screen (X52).
fn prepare(screen: &mut Screen<'_>, cols: u16, top: Option<usize>) -> (Width, Vec<Vec<Slot>>) {
    let rows = usize::from(screen.grid.rows());
    let settled = screen.history.settled();
    let old_cols = screen.grid.cols();
    let lent = screen.history.lent(old_cols);
    let mut lines: Vec<Vec<Slot>> = screen
        .history
        .take_newest(screen.history.len(), old_cols)
        .map(slots)
        .collect();
    lines.extend(screen.grid.take_rows().into_iter().map(slots));
    let screen_start = lines.len() - rows;
    let cursor_line = screen_start + usize::from(screen.cursor.row);
    screen.cursor.pending_wrap &= !screen.cursor.on_char;
    let cursor_col = character_col(&lines[cursor_line], *screen.cursor, cols);
    let saved = saved_mark(screen, &lines[screen_start..], screen_start, cols);
    let home = home_mark(lent, &lines, screen_start, cols);
    if cols < 2 {
        lines.iter_mut().for_each(drop_spacers);
    } else if old_cols < 2 {
        lines.iter_mut().for_each(restore_spacer);
    }
    let mut state = Width {
        cols: usize::from(cols),
        rows,
        reflow: screen.reflow,
        cursor: Point {
            row: i64::from(screen.cursor.row),
            col: cursor_col,
            pending_wrap: screen.cursor.pending_wrap,
        },
        offset: 0,
        top: top.map(|line| Mark::Ahead { line, col: 0 }),
        saved,
        restored: None,
        home,
        lent,
        limit: screen.history.limit(),
        settled,
        floor: 0,
        cursor_carried: false,
    };
    let freed = lent.lines > 0 && blank_under_cursor(&state, &lines) > 0;
    if freed && cols < old_cols {
        state.lent.cols = old_cols;
        state.home = Mark::Ahead {
            line: screen_start,
            col: 0,
        };
    }
    (state, lines)
}

/// Where to follow the first cell that belongs on the screen from: `lent.lines`
/// lines above the screen, whose first line is `lines[screen_start]`. `lines`
/// still have the spacers they had before the change to `cols` columns.
///
/// `lent.col` counts only where the line before goes on on that row. A line that
/// begins there was drawn after the program cleared the row, or came down whole
/// when the pane was widened, and none of it goes into history while a blank row
/// is left (X46).
fn home_mark(lent: Lent, lines: &[Vec<Slot>], screen_start: usize, cols: u16) -> Mark {
    let line = screen_start.saturating_sub(lent.lines);
    let at = CursorState {
        col: to_u16(lent.col),
        ..CursorState::default()
    };
    let goes_on = line > 0 && lines[line - 1].last().is_some_and(|slot| slot.wrap);
    let col = if goes_on {
        character_col(&lines[line], at, cols)
    } else {
        0
    };
    Mark::Ahead { line, col }
}

/// Where to follow `screen`'s saved cursor from. `shown` are the screen's
/// lines before their spacers change for `cols` columns, the first of them
/// input line `start`. A wrap pending puts it on the column after its
/// character, so it moves with what it would print next, unless it is on that
/// character ([`CursorState::on_char`]).
fn saved_mark(screen: &Screen<'_>, shown: &[Vec<Slot>], start: usize, cols: u16) -> Option<Mark> {
    screen.saved.map(|mut at| {
        at.pending_wrap &= !at.on_char;
        let row = usize::from(at.row);
        let mut col = character_col(&shown[row], at, cols);
        if !screen.reflow {
            col = col.min(usize::from(cols) - 1);
        }
        col += usize::from(at.pending_wrap);
        let line = start + row;
        Mark::Ahead { line, col }
    })
}

fn to_u16(n: usize) -> u16 {
    u16::try_from(n).unwrap_or(u16::MAX)
}

fn cursor_state(point: Point) -> CursorState {
    CursorState {
        row: u16::try_from(point.row.max(0)).unwrap_or(u16::MAX),
        col: to_u16(point.col),
        pending_wrap: point.pending_wrap,
        ..CursorState::default()
    }
}

/// The column that the character under `at`, a cursor on `line`, will have
/// once the spacers have changed for `cols` columns (X2). To one column, a
/// cursor on a spacer lands on its character. From one column, a cursor
/// waiting to wrap after a wide character waits after its spacer.
fn character_col(line: &[Slot], at: CursorState, cols: u16) -> usize {
    let col = usize::from(at.col);
    if cols < 2 {
        let spacers = line
            .iter()
            .take(col + 1)
            .filter(|slot| slot.cell.width == CellWidth::WideSpacer)
            .count();
        return col - spacers;
    }
    let after_wide = at.pending_wrap && line.get(col).is_some_and(Slot::is_wide);
    col + usize::from(after_wide)
}

/// Drops the spacer of each wide character of `line`, which in one column is
/// a cell alone (X2). What the spacer carried moves onto the character's
/// cell.
fn drop_spacers(line: &mut Vec<Slot>) {
    let mut kept: Vec<Slot> = Vec::with_capacity(line.len());
    for slot in line.drain(..) {
        if slot.cell.width != CellWidth::WideSpacer {
            kept.push(slot);
        } else if let Some(wide) = kept.last_mut() {
            wide.wrap |= slot.wrap;
            wide.padding |= slot.padding;
        }
    }
    *line = kept;
}

/// Gives the wide character that ends `line`, a line of a one-column screen,
/// its spacer back, and moves what the character's cell carried onto it (X2).
fn restore_spacer(line: &mut Vec<Slot>) {
    let Some(wide) = line.last_mut().filter(|slot| slot.is_wide()) else {
        return;
    };
    let spacer = Slot {
        cell: spacer_after(&wide.cell),
        wrap: mem::take(&mut wide.wrap),
        padding: mem::take(&mut wide.padding),
    };
    line.push(spacer);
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
///
/// On either screen a wrap pending after the character the cursor is on
/// becomes the column after it, which on the alternate screen, not
/// reflowed, is on the same row (X30). alacritty takes it back only when it
/// reflows. The wrap stays pending where no column is left: after a wide
/// character that fills a row of two columns, widened from one (X2), and
/// after a line the join makes exactly as wide as the screen.
fn grow(state: &mut Width, lines: Vec<Vec<Slot>>) -> Vec<Vec<Slot>> {
    if state.cursor.col + 1 < state.cols {
        state.take_pending_wrap();
    }
    let count = lines.len();
    let mut out: Vec<Vec<Slot>> = Vec::with_capacity(count);
    let mut cursor_rows_up = 0;
    for (index, mut line) in lines.into_iter().enumerate() {
        let below = count - 1 - index;
        state.settled_reached(index, out.len());
        let Some(prev) = out.last_mut().filter(|prev| takes_more(state, prev)) else {
            let row = out.len();
            for mark in state.marks() {
                mark.landed(index, |col| (row, col));
            }
            out.push(line);
            continue;
        };
        let (start, moved) = join(state, prev, &mut line);
        let keep = if state.reflow && state.is_cursor_line(below) {
            match cursor_joined(state, start, moved, &line) {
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
        let row = out.len() - 1;
        for mark in state.marks() {
            mark.landed(index, |col| {
                if keep && col >= moved {
                    (row + 1, col - moved)
                } else {
                    (row, start + col)
                }
            });
        }
        if keep {
            if let Some(last) = out.last_mut().and_then(|prev| prev.last_mut()) {
                last.wrap = true;
            }
            out.push(line);
        }
    }
    bring_home(state, &mut out);
    fill_screen(state, &mut out);
    if cursor_rows_up != 0 {
        pull_down(state, &mut out, cursor_rows_up);
    }
    for line in &mut out {
        if line.len() < state.cols {
            line.resize_with(state.cols, Slot::default);
        }
    }
    state.settle_marks(out.len(), 0);
    out
}

/// Moves as much of the start of `line` onto the end of `prev` as fits,
/// dropping the padding `prev` ended with. A wide character that would be
/// cut stays on `line` and `prev` gets padding instead. Returns the column of
/// `prev` the cells start at, and the cells of room it had there, less any
/// padding added.
fn join(state: &Width, prev: &mut Vec<Slot>, line: &mut Vec<Slot>) -> (usize, usize) {
    if let Some(last) = prev.last_mut() {
        last.wrap = false;
    }
    if prev.last().is_some_and(|s| s.padding) {
        prev.pop();
    }
    let start = prev.len();
    let mut room = state.cols - start;
    let taken = line.len().min(room);
    if taken == 0 {
        return (start, room);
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
    (start, room)
}

/// Moves the cursor with the start of its line, which joined the line above:
/// that had room for `room` cells from column `start` on, and `line` is what is
/// left. A cursor on a cell that moved follows it, also onto the newest line of
/// history (X27), and one just after the room follows when nothing is left of
/// its line. Returns how many rows up that took it, or `None` when its line is
/// now empty and goes.
fn cursor_joined(state: &mut Width, start: usize, room: usize, line: &[Slot]) -> Option<usize> {
    let emptied = is_clear(line);
    let col = state.cursor.col;
    if col > room || (col == room && !emptied) {
        state.cursor.col = col - room;
        return Some(0);
    }
    state.cursor.pending_wrap |= col == room;
    state.cursor.col = start + col.min(room - 1);
    (!emptied).then_some(1)
}

/// A line emptied by a join goes: a cursor under it moves with the lines
/// above.
fn line_gone(state: &mut Width, below: usize) {
    if state.is_under_cursor(below) {
        state.cursor.row += 1;
    }
}

/// Narrows `lines`, moving what no longer fits onto the next line when it
/// continues there and onto a new line otherwise. Blank lines under the
/// cursor make room for the lines the screen gains (X46), and other lines under
/// it where text of the cursor's own that was on the screen at the wider width
/// would go into history (X53). The oldest lines, whose rows the history limit
/// would all drop, are skipped rather than split.
fn shrink(state: &mut Width, lines: Vec<Vec<Slot>>) -> Vec<Vec<Slot>> {
    let first = first_kept(state, &lines);
    shrink_from(state, lines, first)
}

/// Narrows `lines` from line `first` on, as [`shrink`] does; the lines
/// before it are dropped unsplit.
fn shrink_from(state: &mut Width, lines: Vec<Vec<Slot>>, first: usize) -> Vec<Vec<Slot>> {
    if state.reflow {
        state.take_pending_wrap();
    }
    let count = lines.len();
    let mut out: Vec<Vec<Slot>> = Vec::with_capacity(count - first);
    let mut carried: Option<Vec<Slot>> = None;
    let mut screen_start = 0;
    for (index, mut line) in lines.into_iter().enumerate().skip(first) {
        let below = count - 1 - index;
        state.settled_reached(index, out.len());
        if below + 1 == state.rows {
            screen_start = out.len();
        }
        let mut front_len = 0;
        if let Some(mut front) = carried.take() {
            if state.is_cursor_line(below) && !mem::take(&mut state.cursor_carried) {
                state.cursor.col += front.len();
            }
            front_len = front.len();
            front.append(&mut line);
            line = front;
        }
        for mark in state.marks() {
            mark.entered(index, front_len);
        }
        carried = split(state, &mut out, line, below);
    }
    make_room(state, &mut out, screen_start);
    fill_screen(state, &mut out);
    let keep = state.rows + (out.len() - state.rows).min(state.limit);
    let drained = out.len() - keep;
    out.drain(..drained);
    state.floor = state.floor.saturating_sub(drained);
    state.settle_marks(out.len(), drained);
    settle_cursor(state, &out);
    out
}

/// The first line narrowing has to split: the newest line that the line
/// before it does not continue onto, and from which on the cells shown down
/// to the cursor are sure to fill the `rows + limit` rows kept, so every row
/// of the lines before it would be dropped. The cells after the cursor do not
/// count, since their rows can be cut (X53). 0 when no line qualifies, or when
/// the screen does not reflow.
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
        let below = lines.len() - 2 - above;
        if shown <= needed && !state.is_under_cursor(below) {
            let to_cursor = if state.is_cursor_line(below) {
                state.cursor.col
            } else {
                usize::MAX
            };
            let cells = pair[1].iter().take(to_cursor);
            shown += cells.filter(|s| s.shows()).count();
        }
        if shown > needed && ends_line(&pair[0]) {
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
            push_last(state, out, line);
            return None;
        }
        let last = state.cols - 1;
        let mut kept = state.cols;
        if state.cols > 1 && line.len() >= state.cols && line[last].is_wide() {
            rest.push_front(mem::replace(&mut line[last], Slot::padding()));
            kept = last;
        }
        if rest.back().is_some_and(|s| s.padding) {
            if rest.len() == 1 {
                line[last].wrap = true;
                push_last(state, out, line);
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
        for mark in state.marks() {
            mark.split(out.len(), kept);
        }
        out.push(line);
        if below >= 1 && rest.len() < state.cols && rest.back().is_some_and(|s| s.wrap) {
            if let Some(end) = rest.back_mut() {
                end.wrap = false;
            }
            carry_cursor(state, below, kept);
            state.marks().for_each(Mark::carried);
            return Some(rest.into());
        }
        new_line_under(state, below, kept);
        rest.resize_with(state.cols.max(rest.len()), Slot::default);
    }
}

/// Pushes the last row of the line being split to `out`: a cell followed on
/// that line ends on it.
fn push_last(state: &mut Width, out: &mut Vec<Vec<Slot>>, line: Vec<Slot>) {
    for mark in state.marks() {
        mark.split(out.len(), usize::MAX);
    }
    out.push(line);
}

/// A line was added at `below`, after the `kept` cells left on it: a
/// cursor on or under it rises with the lines above it, or moves onto the
/// new line when it is past them.
fn new_line_under(state: &mut Width, below: usize, kept: usize) {
    let on_line = state.is_cursor_line(below);
    if (on_line && state.cursor.col < kept) || state.is_under_cursor(below) {
        state.cursor.row -= 1;
    }
    if on_line && state.cursor.col >= kept {
        state.cursor.col -= kept;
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
/// the last column of a line that does not wrap waits there to wrap, as does
/// one anywhere past it on the alternate screen (X30).
fn settle_cursor(state: &mut Width, out: &[Vec<Slot>]) {
    let cols = state.cols;
    if !state.reflow {
        state.cursor.pending_wrap |= state.cursor.col >= cols;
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
