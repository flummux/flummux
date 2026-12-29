//! Which rows are on the screen once the lines have their new width.

use super::{Point, Slot, Width, is_clear, to_i64};

/// Pads `out` with blank lines at the bottom until it fills the screen
/// below the settled lines, which stay in history (X39), moving the cursor
/// up with its line.
pub(super) fn fill_screen(state: &mut Width, out: &mut Vec<Vec<Slot>>) {
    let filled = state.floor + state.rows;
    if out.len() < filled {
        let short = filled - out.len();
        state.cursor.row = (state.cursor.row - to_i64(short)).max(0);
        out.resize_with(filled, || vec![Slot::default(); state.cols]);
    }
}

/// The cursor's line rose `up` rows in the join. Blank lines at the bottom
/// of the screen are dropped so that it stays on its screen row, with lines of
/// history coming down above, but none of the settled ones (X39); where
/// there are none to drop, the cursor moves up instead (X16: lines with
/// content are never dropped). A cursor that would go above the screen goes
/// to the top left, its character staying in history.
pub(super) fn pull_down(state: &mut Width, out: &mut Vec<Vec<Slot>>, up: usize) {
    let spare = out.len() - state.floor - state.rows;
    let droppable = blank_under_cursor(state, out).min(spare);
    let kept = up.saturating_sub(droppable);
    out.truncate(out.len() + kept - up);
    state.cursor = state.clamp(Point {
        row: state.cursor.row - to_i64(kept),
        ..state.cursor
    });
}

/// How many lines at the end of `out` are blank and under the cursor's.
fn blank_under_cursor(state: &Width, out: &[Vec<Slot>]) -> usize {
    let under = usize::try_from(state.cursor_below()).unwrap_or(0);
    let blank_tail = out.iter().rev().take_while(|line| is_clear(line)).count();
    under.min(blank_tail)
}

/// Drops blank lines under the cursor to make room for the rows that
/// splitting the screen's own lines added, so that only the rows left
/// without one push lines into history (X46). `screen_start` is the output
/// row where the screen's first line begins. A cursor still above the
/// screen goes to the top row.
pub(super) fn drop_blank_tail(state: &mut Width, out: &mut Vec<Vec<Slot>>, screen_start: usize) {
    let added = out.len().saturating_sub(screen_start + state.rows);
    let dropped = added.min(blank_under_cursor(state, out));
    out.truncate(out.len() - dropped);
    state.cursor.row = (state.cursor.row + to_i64(dropped)).max(0);
}
