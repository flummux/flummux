//! Which rows are on the screen once the lines have their new width.

use super::{Slot, Width, is_clear, to_i64};

/// Pads `out` with blank lines at the bottom, moving the cursor up with its
/// line: those narrowing took from the screen, as far as the text that belongs
/// on it leaves room for them (X52), and as many as it takes to fill the screen
/// below the settled lines, which stay in history (X39). Lent rows never push
/// the cursor off the top.
pub(super) fn fill_screen(state: &mut Width, out: &mut Vec<Vec<Slot>>) {
    let room = (state.home_row() + state.rows).saturating_sub(out.len());
    let above_cursor = usize::try_from(state.cursor.row).unwrap_or(0);
    let returned = room.min(state.lent.blank).min(above_cursor);
    let short = (state.floor + state.rows).saturating_sub(out.len());
    let added = returned.max(short);
    state.lent.blank -= returned;
    state.cursor.row = (state.cursor.row - to_i64(added)).max(0);
    out.resize_with(out.len() + added, || vec![Slot::default(); state.cols]);
}

/// The cursor's line rose `up` rows in the join, and the cursor with it. Where
/// that takes it above the screen, blank lines at the bottom go so that lines
/// of history come down with it (X27), but none of the settled ones (X39).
/// Lines with content are never dropped (X16): a cursor still above the screen
/// goes to the top left, its character staying in history.
pub(super) fn pull_down(state: &mut Width, out: &mut Vec<Vec<Slot>>, up: usize) {
    state.cursor.row -= to_i64(up);
    let above = usize::try_from(-state.cursor.row).unwrap_or(0);
    let spare = out.len() - state.floor - state.rows;
    let dropped = above.min(spare).min(blank_under_cursor(state, out));
    out.truncate(out.len() - dropped);
    state.cursor.row += to_i64(dropped);
    state.cursor = state.clamp(state.cursor);
}

/// How many lines at the end of `out` are blank and under the cursor's.
pub(super) fn blank_under_cursor(state: &Width, out: &[Vec<Slot>]) -> usize {
    let under = usize::try_from(state.cursor_below()).unwrap_or(0);
    let blank_tail = out.iter().rev().take_while(|line| is_clear(line)).count();
    under.min(blank_tail)
}

/// Drops lines under the cursor from the bottom of `out` to make room for the
/// rows that splitting the screen's own lines added. Blank ones go first, so
/// that only the rows left without one push lines into history (X46). Lines
/// with content go only where the start of the cursor's own line would be
/// pushed out otherwise (X53), and not for the part of it that was in history
/// at the wider width: [`fill_screen`] puts that back there. All of them are
/// lent until widening gives them back as blank rows (X52). `screen_start` is
/// the output row where the screen's first line begins. A cursor still above the
/// screen goes to the top row.
pub(super) fn make_room(state: &mut Width, out: &mut Vec<Vec<Slot>>, screen_start: usize) {
    let above = out.len() - state.rows;
    let blank = blank_under_cursor(state, out).min(above.saturating_sub(screen_start));
    let under = usize::try_from(state.cursor_below()).unwrap_or(0);
    let top = screen_start.max(state.home_row());
    let line = line_start(out, top, out.len() - 1 - under);
    let dropped = blank.max(above.saturating_sub(line).min(under));
    if let Some(saved) = &mut state.saved {
        saved.cut_from(out.len() - dropped, |row| is_clear(&out[row]));
    }
    lend(state, out, dropped);
    if dropped > 0
        && let Some(end) = out.last_mut().and_then(|line| line.last_mut())
    {
        end.wrap = false;
        end.padding = false;
    }
    state.cursor.row = state.cursor.row.max(0);
}

/// Widening a pane that is still narrower than it was can put the first cell
/// that belongs on the screen on a row above it: blank lines under the cursor go
/// so that this row comes down, and no blank row is left below lines that
/// narrowing pushed into history (X52). Where such lines and blank rows were
/// there before, the program has freed the rows, and they stay, as in tmux.
pub(super) fn bring_home(state: &mut Width, out: &mut Vec<Vec<Slot>>) {
    if state.lent.lines > 0 || state.cols >= usize::from(state.lent.cols) {
        return;
    }
    let above = out.len().saturating_sub(state.home_row() + state.rows);
    lend(state, out, above.min(blank_under_cursor(state, out)));
}

/// Takes `count` lines from the bottom of `out`, which are lent until widening
/// gives them back as blank rows (X52). The cursor moves down with its line.
fn lend(state: &mut Width, out: &mut Vec<Vec<Slot>>, count: usize) {
    out.truncate(out.len() - count);
    state.lent.blank += count;
    state.cursor.row += to_i64(count);
}

/// The output row where the line that goes on on row `row` begins, no higher
/// than row `top`.
fn line_start(out: &[Vec<Slot>], top: usize, row: usize) -> usize {
    let wraps = |line: &&Vec<Slot>| line.last().is_some_and(|slot| slot.wrap);
    let above = out.get(top..row).unwrap_or_default();
    row - above.iter().rev().take_while(wraps).count()
}
