//! Test support for the `term` fuzz target in `fuzz/`; not part of this
//! crate's supported API.
//!
//! The target makes a terminal of a size the input picks, then feeds it
//! output within budgets, resizes it, scrolls its view and ends its
//! synchronized updates, as the input says. Output from a pane is untrusted,
//! so after every step it checks the terminal from the inside; [`feed`] lists
//! the checks.

use flummux_types::fuzz::FuzzInput;
use flummux_types::{Cell, CellWidth};

use crate::grid::{Grid, orphan_at};
use crate::notification::{MAX_WAITING, Unfinished};
use crate::rename::NameString;
use crate::terminal::Emulator;
use crate::{Config, MAX_TITLE_BYTES, Size, Terminal};

/// The op that resizes the terminal; two bytes follow.
const RESIZE: u8 = 0xFF;
/// The op that scrolls the view; one byte follows.
const SCROLL: u8 = 0xFE;
/// The op that ends a freeze of the view.
const RELEASE: u8 = 0xFD;
/// The budget byte of a feed that has no budget.
const UNLIMITED: u8 = 0xFC;

/// Test support: the body of the `term` fuzz target, also run over the seed
/// corpus by this module's seed test; the crate itself does not call it.
///
/// Reads `data` as `cols rows history op*`, a byte each for a terminal of
/// `1 + cols % 64` columns and `1 + rows % 32` rows keeping `history % 64`
/// lines, then ops:
///
/// - `0xFF c r` resizes to `1 + c % 64` by `1 + r % 32`;
/// - `0xFE n` scrolls the view `n` lines, `n` read as an `i8`;
/// - `0xFD` ends a freeze of the view;
/// - `b len data` feeds the `len` bytes of `data` through
///   [`Terminal::feed_within`], with a budget of `b` cells, or none for
///   `0xFC`, calling again with what is left until all of it is taken.
///
/// A byte past the end of `data` reads as 0. The terminal is checked after
/// it is made and after every op and every call to `feed_within`.
///
/// # Panics
///
/// Panics when a check fails; that is the finding:
///
/// - E1, sizes: a row of the live screen, the stashed screen or a frozen
///   view is not as wide as the terminal, one of those screens is not as
///   high, there is not a tab stop flag per column, or a resize did not give
///   the size asked for;
/// - E2, pairs: a wide cell not followed by its spacer, or a spacer not
///   preceded by its wide cell, in any of those screens or in history; only
///   in a terminal of one column does a wide cell have no spacer;
/// - E3, cursor: the cursor, as the emulator tracks it or as it is drawn,
///   is outside the screen;
/// - E4, view: the view is further back than history goes, or more lines of
///   history are settled than it holds;
/// - E5, work: a feed takes more bytes than it is given, stops before
///   writing as many cells as its budget (at least 1), or takes nothing
///   twice in a row;
/// - E6, title: the title, or a name string `ESC k` opened or finished, is
///   longer than `MAX_TITLE_BYTES`;
/// - E7, notifications: more than 8 wait, one has a title or text longer
///   than `MAX_TITLE_BYTES`, or an unfinished one holds more than its bound.
pub fn feed(data: &[u8]) {
    let mut input = FuzzInput::new(data);
    let cols = 1 + u16::from(input.byte() % 64);
    let rows = 1 + u16::from(input.byte() % 32);
    let history = usize::from(input.byte() % 64);
    let mut t = Terminal::new(Size::new(cols, rows), Config { history });
    check(&t);
    while !input.is_empty() {
        match input.byte() {
            RESIZE => {
                let cols = 1 + u16::from(input.byte() % 64);
                let rows = 1 + u16::from(input.byte() % 32);
                t.resize(Size::new(cols, rows));
                assert_eq!(t.size(), Size::new(cols, rows), "E1: a resize");
            }
            SCROLL => t.scroll(i32::from(i8::from_ne_bytes([input.byte()]))),
            RELEASE => t.release_sync(),
            budget => {
                let budget = match budget {
                    UNLIMITED => usize::MAX,
                    cells => usize::from(cells),
                };
                let len = usize::from(input.byte());
                feed_all(&mut t, input.take(len), budget);
            }
        }
        check(&t);
    }
}

/// Feeds all of `bytes` within `budget` per call, checking the work bound
/// (E5) on each call and the terminal after it.
fn feed_all(t: &mut Terminal, bytes: &[u8], budget: usize) {
    let spend = u64::try_from(budget.max(1)).unwrap_or(u64::MAX);
    let mut rest = bytes;
    let mut stalled = false;
    loop {
        let before = t.emulator().cells_written;
        let consumed = t.feed_within(rest, budget).consumed;
        let written = t.emulator().cells_written.saturating_sub(before);
        assert!(
            consumed <= rest.len(),
            "E5: a feed took {consumed} of {} bytes",
            rest.len()
        );
        assert!(
            consumed == rest.len() || written >= spend,
            "E5: a feed stopped after {written} of a budget of {spend} cells"
        );
        assert!(
            consumed > 0 || !stalled,
            "E5: two feeds in a row took nothing"
        );
        stalled = consumed == 0;
        check(t);
        rest = &rest[consumed..];
        if rest.is_empty() {
            return;
        }
    }
}

/// Checks the sizes, pairs, cursor, view, title, name strings and
/// notifications of `t` (E1 to E4, E6, E7).
fn check(t: &Terminal) {
    let emu = t.emulator();
    let size = t.size();
    check_screen(&emu.grid, size, "the screen");
    check_screen(&emu.stash.grid, size, "the stashed screen");
    if let Some(frozen) = &emu.frozen {
        check_screen(&frozen.grid, size, "the frozen view");
    }
    assert_eq!(emu.tabs.len(), usize::from(size.cols), "E1: tab stops");
    for line in emu.history.rows() {
        check_pairs(&line.cells, size.cols, "history");
    }
    let tracked = (emu.cursor.row, emu.cursor.col);
    let drawn = t.cursor();
    for (row, col) in [tracked, (drawn.row, drawn.col)] {
        assert!(
            row < size.rows && col < size.cols,
            "E3: the cursor at {row},{col} is outside {size:?}"
        );
    }
    let (back, lines) = t.scroll_position();
    assert!(
        back <= lines,
        "E4: the view is {back} lines back in {lines} of history"
    );
    let (settled, held) = (emu.history.settled(), emu.history.len());
    assert!(
        settled <= held,
        "E4: {settled} lines are settled in {held} of history"
    );
    assert!(
        t.title().len() <= MAX_TITLE_BYTES,
        "E6: the title is {} bytes",
        t.title().len()
    );
    let name_bytes = emu.naming.as_ref().map_or(0, NameString::bytes);
    let finished = emu.window_name.as_ref().map_or(0, String::len);
    assert!(
        name_bytes.max(finished) <= MAX_TITLE_BYTES,
        "E6: a name string is {name_bytes} or {finished} bytes"
    );
    check_notifications(emu);
}

/// Checks what is held of notifications (E7).
fn check_notifications(emu: &Emulator) {
    let waiting = emu.notifications.len();
    assert!(waiting <= MAX_WAITING, "E7: {waiting} notifications wait");
    for (title, text) in &emu.notifications {
        let (title, text) = (title.len(), text.len());
        assert!(
            title.max(text) <= MAX_TITLE_BYTES,
            "E7: a notification is {title} and {text} bytes"
        );
    }
    let held = emu.unfinished.as_ref().map_or(0, Unfinished::bytes);
    assert!(
        held <= Unfinished::MAX_BYTES,
        "E7: an unfinished notification holds {held} bytes"
    );
}

/// Checks that `grid` is `size` (E1) and that no half of a wide character
/// in it stands alone (E2).
fn check_screen(grid: &Grid, size: Size, what: &str) {
    assert_eq!(
        (grid.cols(), grid.rows()),
        (size.cols, size.rows),
        "E1: the size of {what}"
    );
    for row in 0..grid.rows() {
        let cells = grid.row(row).map_or(&[][..], |r| r.cells.as_slice());
        assert_eq!(
            cells.len(),
            usize::from(size.cols),
            "E1: the width of row {row} of {what}"
        );
        check_pairs(cells, size.cols, what);
    }
}

/// Checks that no half of a wide character in `cells`, a row of a terminal
/// of `cols` columns, stands alone (E2).
fn check_pairs(cells: &[Cell], cols: u16, what: &str) {
    let orphan = (0..cells.len()).find(|&col| orphan_at(cells, col));
    assert!(
        orphan.is_none(),
        "E2: half a wide character stands alone in {what}, column {orphan:?}"
    );
    let lone = matches!(cells, [cell] if cell.width == CellWidth::Wide);
    assert!(
        !lone || cols == 1,
        "E2: a wide character has no spacer in {what}, {cols} columns wide"
    );
}

#[cfg(test)]
mod tests {
    use flummux_types::fuzz::check_seeds;

    use super::feed;

    #[test]
    fn the_seed_corpus_holds_the_invariants() {
        check_seeds("term", 9, feed);
    }
}
