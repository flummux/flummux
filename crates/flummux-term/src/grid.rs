//! The rows of the live screen, and the history above it.

use std::collections::VecDeque;
use std::mem;
use std::ops::Range;
use std::sync::Arc;

use flummux_protocol::{Attrs, Cell, CellWidth, Color};

use crate::cell::blank_with_bg;

/// What a cell can carry besides its contents, as it moves with the cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    /// Printing wrapped from this cell onto the next row. Only on the last
    /// cell does it join the rows; an edit can move it along the row.
    Wrap,
    /// The cell is padding, left because the wide character that starts
    /// the next row did not fit. Reflow drops it when the rows join again.
    Padding,
}

/// One screen row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    /// The row's cells. A screen row has one per column; a line of history
    /// may stop early (see [`History`]).
    pub(crate) cells: Vec<Cell>,
    /// The columns whose cells carry an [`End`], in no order.
    ends: Vec<(u16, End)>,
}

impl Row {
    /// A row of `cols` copies of `blank` with no ends.
    pub(crate) fn filled(cols: u16, blank: &Cell) -> Row {
        Row::of(vec![blank.clone(); usize::from(cols)])
    }

    /// A row of `cells` with no ends.
    pub(crate) fn of(cells: Vec<Cell>) -> Row {
        Row {
            cells,
            ends: Vec::new(),
        }
    }

    /// The row with its cells extended with default blanks to `cols`.
    pub(crate) fn padded(mut self, cols: u16) -> Row {
        self.cells.resize(usize::from(cols), Cell::default());
        self
    }

    /// How many of its cells the row needs: up to the last that is not a
    /// default blank or that carries an end.
    fn needed(&self) -> usize {
        const BLANK: Cell = Cell::blank();
        let shown = self.cells.iter().rposition(|cell| *cell != BLANK);
        let ended = self.ends.iter().map(|&(col, _)| usize::from(col)).max();
        shown
            .max(ended)
            .map_or(0, |col| (col + 1).min(self.cells.len()))
    }

    /// Whether the row continues on the next: its last cell wrapped.
    #[cfg(test)]
    pub(crate) fn wraps(&self) -> bool {
        self.last_has(End::Wrap)
    }

    /// Whether the row's last cell is padding, left for a wide character
    /// that starts the next row.
    pub(crate) fn pads_last(&self) -> bool {
        self.last_has(End::Padding)
    }

    fn last_has(&self, end: End) -> bool {
        let last = self.cells.len().checked_sub(1);
        let last = last.and_then(|col| u16::try_from(col).ok());
        last.is_some_and(|col| self.has(col, end))
    }

    /// Whether cell `col` carries `end`.
    pub(crate) fn has(&self, col: u16, end: End) -> bool {
        self.ends.contains(&(col, end))
    }

    /// Gives cell `col` `end`.
    pub(crate) fn set(&mut self, col: u16, end: End) {
        if !self.has(col, end) {
            self.ends.push((col, end));
        }
    }

    /// Gives cell `col` `end` without looking for it first, for building a
    /// row a column at a time, when the cell cannot carry it yet.
    pub(crate) fn add(&mut self, col: u16, end: End) {
        self.ends.push((col, end));
    }

    /// Takes `end` from cell `col`.
    pub(crate) fn unset(&mut self, col: u16, end: End) {
        self.ends.retain(|&e| e != (col, end));
    }

    /// Takes every end from the cells in columns `from..to`, as writing or
    /// erasing them does.
    pub(crate) fn clear_ends(&mut self, from: usize, to: usize) {
        self.ends
            .retain(|&(col, _)| !(from..to).contains(&usize::from(col)));
    }

    /// Takes every wrap and every padding from the row, as when the row it
    /// continued onto is gone or cleared (X17, X36): it no longer joins the
    /// next row, and no cell stands in for a wide character there (X31).
    pub(crate) fn clear_continuation(&mut self) {
        self.ends.clear();
    }

    /// Moves the ends of the cells from column `from` on by `by`, right
    /// when `right` and left otherwise, as the cells move. The ends of
    /// cells moved off the row, or deleted by a move left, go.
    pub(crate) fn shift_ends(&mut self, from: usize, by: usize, right: bool) {
        let len = self.cells.len();
        self.ends.retain_mut(|(col, _)| {
            let c = usize::from(*col);
            if c < from {
                return true;
            }
            let moved = if right {
                Some(c + by).filter(|&c| c < len)
            } else {
                c.checked_sub(by).filter(|&c| c >= from)
            };
            match moved.and_then(|c| u16::try_from(c).ok()) {
                Some(c) => {
                    *col = c;
                    true
                }
                None => false,
            }
        });
    }

    /// The row's ends.
    pub(crate) fn ends(&self) -> &[(u16, End)] {
        &self.ends
    }

    /// Blanks each half of a wide character whose other half is gone, as an
    /// erase, insert or delete over half of one leaves it. Returns how many
    /// cells it blanked.
    pub(crate) fn blank_orphans(&mut self) -> usize {
        let mut blanked = 0;
        for col in 0..self.cells.len() {
            if orphan_at(&self.cells, col) {
                self.cells[col] = Cell::default();
                blanked += 1;
            }
        }
        blanked
    }

    /// Whether the row shows nothing: no cell of it does. The row's ends do
    /// not count: a wrap or padding mark shows nothing (X38).
    fn is_blank(&self) -> bool {
        self.cells.iter().all(draws_nothing)
    }
}

/// Whether cell `col` of `cells` is half of a wide character whose other
/// half is gone: a wide cell not followed by its spacer, or a spacer not
/// preceded by a wide cell. A wide cell that is all of `cells` is no orphan:
/// a row of one column holds a wide character without its spacer (X2).
pub(crate) fn orphan_at(cells: &[Cell], col: usize) -> bool {
    let width = |c: usize| cells.get(c).map(|cell| cell.width);
    match width(col) {
        Some(CellWidth::Wide) => cells.len() > 1 && width(col + 1) != Some(CellWidth::WideSpacer),
        Some(CellWidth::WideSpacer) => col == 0 || width(col - 1) != Some(CellWidth::Wide),
        _ => false,
    }
}

/// Whether nothing of `cell` can be seen: a space or tab with no marks, on
/// the default background, with no attribute that draws on a blank. Its text
/// colour does not matter, and neither do bold, dim, italic, blink and
/// hidden.
fn draws_nothing(cell: &Cell) -> bool {
    let drawn = [Attrs::REVERSE, Attrs::UNDERLINE, Attrs::STRIKE];
    matches!(cell.ch, ' ' | '\t')
        && cell.zerowidth.is_empty()
        && cell.bg == Color::Default
        && !drawn.iter().any(|&attr| cell.attrs.contains(attr))
}

/// Whether reflow may drop `cell` from the end of a line: nothing of it can
/// be seen, it is no half of a wide character, and its text colour is the
/// default.
pub(crate) fn shows_nothing(cell: &Cell) -> bool {
    draws_nothing(cell) && cell.width == CellWidth::Normal && cell.fg == Color::Default
}

/// The live screen. Rows are shared so a copy of the screen costs a pointer
/// per row; every write goes through [`Grid::row_mut`], which copies a row
/// only while a copy of it is held elsewhere.
#[derive(Debug, Clone)]
pub(crate) struct Grid {
    rows: Vec<Arc<Row>>,
    cols: u16,
}

impl Grid {
    /// A blank screen of `cols` x `rows`.
    pub(crate) fn new(cols: u16, rows: u16) -> Grid {
        let blank = Arc::new(Row::filled(cols, &Cell::default()));
        Grid {
            rows: vec![blank; usize::from(rows)],
            cols,
        }
    }

    /// Columns per row.
    pub(crate) fn cols(&self) -> u16 {
        self.cols
    }

    /// Number of rows.
    pub(crate) fn rows(&self) -> u16 {
        u16::try_from(self.rows.len()).unwrap_or(u16::MAX)
    }

    /// Row `row`, if it is on the screen.
    pub(crate) fn row(&self, row: u16) -> Option<&Row> {
        self.rows.get(usize::from(row)).map(Arc::as_ref)
    }

    /// Row `row` for writing, if it is on the screen.
    pub(crate) fn row_mut(&mut self, row: u16) -> Option<&mut Row> {
        self.rows.get_mut(usize::from(row)).map(Arc::make_mut)
    }

    /// Cell (`row`, `col`), if it is on the screen.
    pub(crate) fn cell(&self, row: u16, col: u16) -> Option<&Cell> {
        self.row(row)?.cells.get(usize::from(col))
    }

    /// Cell (`row`, `col`) for writing, if it is on the screen.
    pub(crate) fn cell_mut(&mut self, row: u16, col: u16) -> Option<&mut Cell> {
        self.row_mut(row)?.cells.get_mut(usize::from(col))
    }

    /// Moves rows `top..bottom` up by `lines`, filling the bottom with rows
    /// of `blank`. The rows moved off the top are handed to `gone`, top
    /// first.
    pub(crate) fn scroll_up(
        &mut self,
        top: u16,
        bottom: u16,
        lines: u16,
        blank: &Cell,
        gone: impl FnMut(Arc<Row>),
    ) {
        self.scroll(top, bottom, lines, blank, true, gone);
    }

    /// Moves rows `top..bottom` down by `lines`, dropping the bottom ones and
    /// filling the top with rows of `blank`.
    pub(crate) fn scroll_down(&mut self, top: u16, bottom: u16, lines: u16, blank: &Cell) {
        self.scroll(top, bottom, lines, blank, false, drop);
    }

    /// Moves rows `top..bottom` by up to the region's height, up or down,
    /// handing the rows moved out to `gone` in order and filling the rows
    /// left behind with rows of `blank`.
    fn scroll(
        &mut self,
        top: u16,
        bottom: u16,
        lines: u16,
        blank: &Cell,
        up: bool,
        mut gone: impl FnMut(Arc<Row>),
    ) {
        let (top, bottom) = (usize::from(top), usize::from(bottom).min(self.rows.len()));
        if top >= bottom {
            return;
        }
        let lines = usize::from(lines).min(bottom - top);
        let region = &mut self.rows[top..bottom];
        let vacated = if up {
            region.rotate_left(lines);
            bottom - lines..bottom
        } else {
            region.rotate_right(lines);
            top..top + lines
        };
        let fresh = Arc::new(Row::filled(self.cols, blank));
        for row in &mut self.rows[vacated] {
            gone(mem::replace(row, Arc::clone(&fresh)));
        }
    }

    /// How many rows there are from the top down to the last one that is
    /// not blank, or 0 if every row is. A row shared with the blank row
    /// below it is not looked at again, so a cleared screen costs a pointer
    /// per row.
    pub(crate) fn rows_in_use(&self) -> u16 {
        let mut blank: Option<&Arc<Row>> = None;
        let last = self.rows.iter().rposition(|row| {
            if blank.is_some_and(|seen| Arc::ptr_eq(seen, row)) {
                return false;
            }
            blank = row.is_blank().then_some(row);
            blank.is_none()
        });
        last.map_or(0, |row| u16::try_from(row + 1).unwrap_or(u16::MAX))
    }

    /// Blanks every row with background `bg`. Returns the cells it wrote.
    pub(crate) fn clear(&mut self, bg: Color) -> usize {
        self.fill_rows(0..self.rows(), &blank_with_bg(bg))
    }

    /// Replaces rows `rows` with rows of `cell`, all one shared row, so the
    /// fill makes a single row and a later write copies only the row it
    /// writes. Returns the cells it wrote.
    pub(crate) fn fill_rows(&mut self, rows: Range<u16>, cell: &Cell) -> usize {
        let rows = usize::from(rows.start)..usize::from(rows.end).min(self.rows.len());
        let Some(slots) = self.rows.get_mut(rows) else {
            return 0;
        };
        let fresh = Arc::new(Row::filled(self.cols, cell));
        for slot in &mut *slots {
            *slot = Arc::clone(&fresh);
        }
        slots.len() * usize::from(self.cols)
    }

    /// Whether row `row` of this screen and of `other` are one shared row.
    #[cfg(test)]
    pub(crate) fn shares_row(&self, other: &Grid, row: u16) -> bool {
        let row = usize::from(row);
        match (self.rows.get(row), other.rows.get(row)) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    /// The rows, top first, each shared rather than copied.
    pub(crate) fn shared_rows(&self) -> impl Iterator<Item = Arc<Row>> + '_ {
        self.rows.iter().cloned()
    }

    /// Takes every row out, top first, leaving the screen empty.
    pub(crate) fn take_rows(&mut self) -> Vec<Row> {
        mem::take(&mut self.rows)
            .into_iter()
            .map(Arc::unwrap_or_clone)
            .collect()
    }

    /// Makes `rows`, top first, the screen's rows, each `cols` cells long.
    pub(crate) fn set_rows(&mut self, rows: Vec<Row>, cols: u16) {
        self.rows = rows.into_iter().map(Arc::new).collect();
        self.cols = cols;
    }
}

/// Row `row` of a view whose top `shown` rows are lines of `history`, as
/// far back as its view is, with `grid` below them.
pub(crate) fn view_row<'a>(
    grid: &'a Grid,
    history: &'a History,
    shown: usize,
    row: u16,
) -> Option<&'a Row> {
    match usize::from(row).checked_sub(shown) {
        Some(on_screen) => grid.row(u16::try_from(on_screen).ok()?),
        None => history.view_row(row),
    }
}

/// The lines that scrolled off the top of the primary screen, or of a
/// region on it (X49), oldest first, and how far back the view is into them.
///
/// A line holds its cells only up to the last that is not a default blank
/// or that carries an end; the cells after it, up to the width, are
/// default blanks.
#[derive(Debug, Clone)]
pub(crate) struct History {
    rows: VecDeque<Arc<Row>>,
    /// The row with no cells that every line holding none shares.
    empty: Arc<Row>,
    limit: usize,
    /// Lines of history the view shows above the live screen.
    offset: usize,
    /// Lines ever pushed, wrapping. Clearing leaves it.
    pushed: u64,
    /// How many of the oldest lines never come back onto the screen (X39).
    settled: usize,
    /// What narrowing took from the screen (X52).
    lent: Lent,
    /// What the newest line lost when only its first rows left a region.
    parted: Option<Parted>,
}

/// What narrowing took from the primary screen, for widening to give back
/// (X52).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Lent {
    /// Rows taken from the bottom of the screen, which widening gives back as
    /// blank ones: blank rows, and rows with text that were cut (X53).
    pub(crate) blank: usize,
    /// The newest lines of history that would be on the screen had it not
    /// been narrowed.
    pub(crate) lines: usize,
    /// Where the text that belongs on the screen begins in the oldest of
    /// those lines, or in the top row when there are none. The cells before
    /// it were in history at the wider width. It counts only while the line
    /// before goes on on that row: all of a line that begins there belongs on
    /// the screen.
    pub(crate) col: usize,
    /// The width of the screen when that text began at its top left.
    pub(crate) cols: u16,
}

impl Lent {
    /// A row left the top of the screen for history. The wider screen would
    /// have had a blank row for it while one is lent, so it still belongs on
    /// the screen; otherwise the oldest row that did leaves it.
    fn row_left(&mut self) {
        if self.blank > 0 {
            self.blank -= 1;
            self.lines += 1;
        } else {
            self.col = 0;
        }
    }

    /// The newest `n` lines came back onto the screen.
    fn came_back(&mut self, n: usize) {
        if n > self.lines {
            self.col = 0;
        }
        self.lines = self.lines.saturating_sub(n);
    }
}

/// The newest line's ends, kept while the row it goes on on is on the screen
/// below others (X49).
#[derive(Debug, Clone)]
struct Parted {
    ends: Vec<(u16, End)>,
    /// The row the line goes on on.
    rest: Arc<Row>,
}

impl History {
    /// An empty history keeping at most `limit` lines.
    pub(crate) fn new(limit: usize) -> History {
        History {
            rows: VecDeque::new(),
            empty: Arc::new(Row::of(Vec::new())),
            limit,
            offset: 0,
            pushed: 0,
            settled: 0,
            lent: Lent::default(),
            parted: None,
        }
    }

    /// The lines, oldest first.
    pub(crate) fn rows(&self) -> &VecDeque<Arc<Row>> {
        &self.rows
    }

    /// `row` cut after its last cell that is not a default blank or that
    /// carries an end. A row shared elsewhere is copied rather than cut.
    fn trimmed(&self, mut row: Arc<Row>) -> Arc<Row> {
        let keep = row.needed();
        if keep == row.cells.len() {
            return row;
        }
        if keep == 0 {
            return Arc::clone(&self.empty);
        }
        if let Some(owned) = Arc::get_mut(&mut row) {
            owned.cells.truncate(keep);
            owned.cells.shrink_to_fit();
            return row;
        }
        Arc::new(Row {
            cells: row.cells[..keep].to_vec(),
            ends: row.ends.clone(),
        })
    }

    /// How many lines have been pushed, wrapping. Only the difference
    /// between two counts means anything.
    pub(crate) fn pushed(&self) -> u64 {
        self.pushed
    }

    /// Lines held.
    pub(crate) fn len(&self) -> usize {
        self.rows.len()
    }

    /// Lines of history the view shows above the live screen.
    pub(crate) fn offset(&self) -> usize {
        self.offset
    }

    /// The most lines it keeps.
    pub(crate) fn limit(&self) -> usize {
        self.limit
    }

    /// How many of the oldest lines are settled: they were in history when
    /// ED 2, a reset or ED 0 from the top left (X41) cleared the screen, and
    /// never come back onto it (X39).
    pub(crate) fn settled(&self) -> usize {
        self.settled
    }

    /// Settles the oldest `lines` lines, at most all of them, and no others.
    /// A line that [`History::part`] ended has then ended for good (X49).
    pub(crate) fn settle(&mut self, lines: usize) {
        self.end_parted();
        self.settled = lines.min(self.rows.len());
    }

    /// What narrowing took from the screen, which is `cols` columns wide:
    /// nothing at the width it was taken from, or at a wider one (X52).
    pub(crate) fn lent(&self, cols: u16) -> Lent {
        if cols < self.lent.cols {
            self.lent
        } else {
            Lent {
                cols,
                ..Lent::default()
            }
        }
    }

    /// Records what narrowing has taken from the screen by now (X52).
    pub(crate) fn lend(&mut self, lent: Lent) {
        self.lent = lent;
    }

    /// Makes the end that [`History::part`] gave a line final: no row is its
    /// rest any more (X49).
    pub(crate) fn end_parted(&mut self) {
        self.parted = None;
    }

    /// Puts the view `offset` lines back, but no further than the oldest
    /// line.
    pub(crate) fn set_offset(&mut self, offset: usize) {
        self.offset = offset.min(self.rows.len());
    }

    /// Adds `row` as the newest line, dropping the oldest past the limit.
    /// A view that is back moves one line further back, so it keeps
    /// showing the same lines until it reaches the oldest one.
    pub(crate) fn push(&mut self, row: Arc<Row>) {
        if self.limit == 0 {
            return;
        }
        self.parted = None;
        if self.rows.len() == self.limit {
            self.rows.pop_front();
            self.settled = self.settled.saturating_sub(1);
        }
        let row = self.trimmed(row);
        self.rows.push_back(row);
        self.lent.row_left();
        self.pushed = self.pushed.wrapping_add(1);
        if self.offset > 0 {
            self.offset = (self.offset + 1).min(self.rows.len());
        }
    }

    /// Ends the newest line if it goes on on `rest`, which is not the row
    /// below it (X49), until [`History::rejoin`] finds that row next.
    pub(crate) fn part(&mut self, rest: Arc<Row>) {
        if let Some(row) = self.rows.back_mut()
            && !row.ends.is_empty()
        {
            let ends = mem::take(&mut Arc::make_mut(row).ends);
            self.parted = Some(Parted { ends, rest });
        }
    }

    /// Joins the newest line to `next`, the top row of a region below the top
    /// row, about to be pushed, if [`History::part`] ended it before a row
    /// that reads the same. Ends it otherwise: it went on on the top row of
    /// the screen, or on a row that has changed since (X49). Only the cells
    /// count, since an edit of the row below can take `next`'s ends.
    pub(crate) fn rejoin(&mut self, next: &Row) {
        let parted = self.parted.take();
        let ends = parted
            .filter(|parted| parted.rest.cells == next.cells)
            .map_or_else(Vec::new, |parted| parted.ends);
        if let Some(row) = self.rows.back_mut()
            && row.ends != ends
        {
            Arc::make_mut(row).ends = ends;
        }
    }

    /// Removes the newest `n` lines and yields them oldest first, each
    /// `cols` cells long, padding each only as it is taken. The view stays
    /// where it is.
    pub(crate) fn take_newest(&mut self, n: usize, cols: u16) -> impl Iterator<Item = Row> {
        let from = self.rows.len().saturating_sub(n);
        self.settled = self.settled.min(from);
        self.lent.came_back(n);
        self.parted = None;
        self.rows
            .drain(from..)
            .map(move |row| Arc::unwrap_or_clone(row).padded(cols))
    }

    /// Adds `rows` as the newest lines, oldest first, with no limit and no
    /// move of the view: the caller has applied both.
    pub(crate) fn refill(&mut self, rows: impl IntoIterator<Item = Row>) {
        for row in rows {
            let row = self.trimmed(Arc::new(row));
            self.rows.push_back(row);
        }
    }

    /// The newest line for writing, copied first if it is shared.
    pub(crate) fn newest_mut(&mut self) -> Option<&mut Row> {
        self.rows.back_mut().map(Arc::make_mut)
    }

    /// Drops every line and returns the view to the live screen.
    pub(crate) fn clear(&mut self) {
        self.rows.clear();
        self.offset = 0;
        self.settled = 0;
        self.lent = Lent::default();
    }

    /// The line on row `row` of the view, if that row shows history.
    pub(crate) fn view_row(&self, row: u16) -> Option<&Row> {
        let row = usize::from(row);
        let above = self.offset.checked_sub(row + 1)?;
        self.rows.get(self.rows.len() - 1 - above).map(Arc::as_ref)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{Grid, orphan_at};
    use flummux_protocol::{Cell, CellWidth, Color};

    use crate::cell::blank_with_bg;
    use crate::testing::{cell, rows, term, text};
    use crate::{Config, Size, Terminal};

    fn grid_with_rows(labels: &str) -> Grid {
        let rows = u16::try_from(labels.len()).unwrap();
        let mut grid = Grid::new(2, rows);
        for (row, ch) in (0..rows).zip(labels.chars()) {
            grid.cell_mut(row, 0).unwrap().ch = ch;
        }
        grid
    }

    fn labels(grid: &Grid) -> String {
        (0..grid.rows())
            .map(|row| grid.cell(row, 0).unwrap().ch)
            .collect()
    }

    #[test]
    fn orphan_at_finds_lone_halves() {
        let of = |width| Cell {
            width,
            ..Cell::default()
        };
        let (w, s, n) = (
            of(CellWidth::Wide),
            of(CellWidth::WideSpacer),
            of(CellWidth::Normal),
        );
        let orphans = |cells: &[Cell]| -> Vec<usize> {
            (0..cells.len())
                .filter(|&col| orphan_at(cells, col))
                .collect()
        };
        assert_eq!(orphans(&[w.clone(), s.clone()]), []);
        assert_eq!(orphans(&[w.clone(), n.clone()]), [0]);
        assert_eq!(orphans(&[n.clone(), s.clone()]), [1]);
        assert_eq!(orphans(&[s]), [0]);
        assert_eq!(orphans(std::slice::from_ref(&w)), []);
        assert_eq!(orphans(&[n, w]), [1]);
    }

    #[test]
    fn filled_rows_share_one_row_until_one_is_written() {
        let mut grid = grid_with_rows("abcd");
        let x = Cell {
            ch: 'x',
            ..Cell::default()
        };
        assert_eq!(grid.fill_rows(1..3, &x), 4);
        assert!(Arc::ptr_eq(&grid.rows[1], &grid.rows[2]));
        assert_eq!(labels(&grid), "axxd");
        grid.cell_mut(2, 0).unwrap().ch = 'y';
        assert_eq!(labels(&grid), "axyd");
        assert_eq!(grid.fill_rows(3..9, &x), 2, "rows past the screen are none");
    }

    #[test]
    fn rows_in_use_looks_past_shared_blank_rows() {
        let mut grid = grid_with_rows("ab");
        grid.fill_rows(0..2, &Cell::default());
        assert_eq!(grid.rows_in_use(), 0);
        grid.cell_mut(0, 0).unwrap().ch = 'a';
        assert_eq!(grid.rows_in_use(), 1);
    }

    #[test]
    fn scrolling_a_region_leaves_the_rows_outside_it() {
        let mut grid = grid_with_rows("abcd");
        grid.scroll_up(1, 3, 1, &Cell::default(), drop);
        assert_eq!(labels(&grid), "ac d");
    }

    #[test]
    fn scrolled_in_rows_take_the_blank_given() {
        let mut grid = grid_with_rows("ab");
        grid.scroll_up(0, 2, 5, &blank_with_bg(Color::Indexed(4)), drop);
        assert_eq!(grid.cell(1, 1).unwrap().bg, Color::Indexed(4));
        assert_eq!(labels(&grid), "  ");
    }

    #[test]
    fn a_copy_of_the_screen_is_unchanged_by_writes() {
        let mut grid = grid_with_rows("ab");
        let copy = grid.clone();
        grid.cell_mut(0, 0).unwrap().ch = 'z';
        assert_eq!(labels(&copy), "ab");
        assert_eq!(labels(&grid), "zb");
    }

    /// A 10 x 3 terminal keeping `history` lines, fed `bytes`.
    fn with_history(history: usize, bytes: &[u8]) -> Terminal {
        let mut t = Terminal::new(Size::new(10, 3), Config { history });
        t.feed(bytes);
        t
    }

    /// Asserts the view is on the live screen, showing `expected`, with
    /// `history` lines above it.
    fn assert_live(t: &Terminal, history: usize, expected: [&str; 3]) {
        assert_eq!(t.scroll_position(), (0, history));
        assert_eq!(rows(t), expected);
        assert!(t.cursor().visible);
    }

    /// Lines `a` to `j`, ending with the cursor after `j`.
    const TEN: &[u8] = b"a\r\nb\r\nc\r\nd\r\ne\r\nf\r\ng\r\nh\r\ni\r\nj";

    #[test]
    fn lines_scrolled_off_the_top_go_to_history() {
        let mut t = with_history(100, b"a\r\nb\r\nc\r\nd");
        assert_eq!(t.scroll_position(), (0, 1));
        t.scroll(1);
        assert_eq!(rows(&t), ["a", "b", "c"]);
        assert!(!t.cursor().visible);
        t.reset_scroll();
        assert_live(&t, 1, ["b", "c", "d"]);
    }

    #[test]
    fn history_drops_its_oldest_lines_past_the_limit() {
        let mut t = with_history(2, TEN);
        assert_eq!(t.scroll_position(), (0, 2));
        t.scroll(9);
        assert_eq!(rows(&t), ["f", "g", "h"]);
    }

    #[test]
    fn no_history_is_kept_at_a_limit_of_zero() {
        let mut t = with_history(0, TEN);
        t.scroll(3);
        assert_live(&t, 0, ["h", "i", "j"]);
    }

    #[test]
    fn scrolling_stops_at_the_oldest_line_and_the_live_screen() {
        let mut t = with_history(100, TEN);
        t.scroll(1);
        t.scroll(i32::MAX);
        assert_eq!(t.scroll_position(), (7, 7));
        t.scroll(-2);
        assert_eq!(t.scroll_position(), (5, 7));
        t.scroll(i32::MIN);
        assert_eq!(t.scroll_position(), (0, 7));
    }

    #[test]
    fn output_while_scrolled_back_keeps_the_view_on_its_line() {
        let mut t = with_history(100, TEN);
        t.scroll(2);
        let before = rows(&t);
        t.feed(b"\r\nk\r\nl");
        assert_eq!(t.scroll_position(), (4, 9));
        assert_eq!(rows(&t), before);
    }

    #[test]
    fn a_full_history_keeps_the_view_on_its_line_then_holds_it_at_the_oldest() {
        let mut t = with_history(4, TEN);
        t.scroll(2);
        let before = rows(&t);
        t.feed(b"\r\nk");
        assert_eq!(t.scroll_position(), (3, 4));
        assert_eq!(rows(&t), before);
        t.feed(b"\r\nl\r\nm");
        assert_eq!(t.scroll_position(), (4, 4));
        assert_eq!(rows(&t), ["g", "h", "i"]);
    }

    /// X5: the oracle moves the view by the lines a region scrolls once its
    /// history is full, though DL in a region makes no history.
    #[test]
    fn a_full_history_with_a_top_margin_region_keeps_the_view() {
        let mut t = with_history(4, TEN);
        t.scroll(2);
        let before = rows(&t);
        t.feed(b"\x1b[2;3r\x1b[2;1H\x1b[2M");
        assert_eq!(t.scroll_position(), (2, 4));
        assert_eq!(rows(&t), before);
    }

    /// X49: alacritty drops the lines that leave a region below the top row.
    #[test]
    fn x49_lines_scrolled_out_of_a_region_below_the_top_row_make_history() {
        for scroll in [
            "2S",
            "S\x1b[S",
            "3;1H\n\n",
            "3;1H\x1bD\x1bD",
            "3;1H\x1bE\x1bE",
        ] {
            let bytes = format!("a\r\nb\r\nc\r\nd\x1b[2;3r\x1b[{scroll}");
            let mut t = term(10, 4, bytes.as_bytes());
            assert_eq!(t.scroll_position(), (0, 2), "{scroll:?}");
            assert_eq!(rows(&t), ["a", "", "", "d"], "{scroll:?}");
            t.scroll(2);
            assert_eq!(rows(&t), ["b", "c", "a", ""], "{scroll:?}");
        }
    }

    #[test]
    fn x49_a_region_on_the_alternate_screen_makes_no_history() {
        let t = with_history(100, b"a\r\nb\x1b[?1049h\x1b[2;3r\x1b[2S\x1b[?1049l");
        assert_eq!(t.scroll_position(), (0, 0));
    }

    #[test]
    fn x49_blank_lines_that_left_a_region_share_one_row() {
        let t = with_history(100, b"\x1b[2;3r\x1b[S\x1b[S");
        let history = t.emulator().history.rows();
        assert!(Arc::ptr_eq(&history[0], &history[1]));
    }

    #[test]
    fn x49_a_region_below_the_top_row_leaves_a_scrolled_view_on_its_lines() {
        let mut t = with_history(100, TEN);
        t.scroll(3);
        let before = rows(&t);
        t.feed(b"\x1b[2;3r\x1b[S");
        assert_eq!(t.scroll_position(), (4, 8));
        assert_eq!(rows(&t), before);
    }

    #[test]
    fn x49_lines_that_left_a_region_come_back_above_it_when_the_pane_grows() {
        let mut t = with_history(100, b"a\r\nb\r\nc\x1b[2;3r\x1b[S");
        t.resize(Size::new(10, 4));
        assert_eq!(rows(&t), ["b", "a", "c", ""]);
        assert_eq!(t.scroll_position(), (0, 0));
    }

    #[test]
    fn a_region_at_the_top_makes_history_and_keeps_the_rows_below() {
        let mut t = with_history(100, b"a\r\nb\r\nc\x1b[1;2r\x1b[2;1H\n");
        assert_eq!(rows(&t), ["b", "", "c"]);
        t.scroll(1);
        assert_eq!(rows(&t), ["a", "b", ""]);
    }

    /// X44: alacritty moves the deleted lines into history.
    #[test]
    fn x44_deleting_lines_makes_no_history() {
        for (delete, left) in [
            ("\x1b[H\x1b[M", ["b", "c", ""]),
            ("\x1b[H\x1b[2M", ["c", "", ""]),
            ("\x1b[H\x1b[99M", ["", "", ""]),
            ("\x1b[1;2r\x1b[H\x1b[M", ["b", "", "c"]),
            ("\x1b[2;3r\x1b[2;1H\x1b[M", ["a", "c", ""]),
        ] {
            let t = with_history(100, format!("a\r\nb\r\nc{delete}").as_bytes());
            assert_eq!(t.scroll_position(), (0, 0), "{delete:?}");
            assert_eq!(rows(&t), left, "{delete:?}");
        }
    }

    #[test]
    fn x44_deleting_lines_pushes_nothing_out_of_a_full_history() {
        let mut t = with_history(2, TEN);
        t.feed(b"\x1b[H\x1b[2M");
        assert_live(&t, 2, ["j", "", ""]);
        t.scroll(9);
        assert_eq!(rows(&t), ["f", "g", "j"]);
    }

    #[test]
    fn x44_deleting_lines_leaves_a_scrolled_view_where_it_is() {
        let mut t = with_history(100, TEN);
        t.scroll(2);
        t.feed(b"\x1b[H\x1b[M");
        assert_eq!(t.scroll_position(), (2, 7));
        assert_eq!(rows(&t), ["f", "g", "i"]);
    }

    #[test]
    fn x44_lines_that_scroll_off_after_a_delete_still_make_history() {
        let mut t = with_history(100, b"a\r\nb\r\nc\x1b[H\x1b[M\x1b[3;1H\n");
        assert_live(&t, 1, ["c", "", ""]);
        t.scroll(1);
        assert_eq!(rows(&t), ["b", "c", ""]);
    }

    #[test]
    fn scrolling_down_makes_no_history() {
        let t = with_history(100, b"a\r\nb\r\nc\x1b[H\x1bM\x1b[T\x1b[L");
        assert_eq!(t.scroll_position(), (0, 0));
    }

    #[test]
    fn ed_3_clears_history_and_returns_the_view() {
        let mut t = with_history(100, TEN);
        t.scroll(3);
        t.feed(b"\x1b[3J");
        assert_live(&t, 0, ["h", "i", "j"]);
    }

    #[test]
    fn ed_2_moves_the_rows_in_use_into_history() {
        let mut t = with_history(100, b"a\r\nb\x1b[2J");
        assert_live(&t, 2, ["", "", ""]);
        t.scroll(2);
        assert_eq!(rows(&t), ["a", "b", ""]);
    }

    /// Every sequence that clears the primary screen into history.
    const CLEARS: [&str; 3] = ["\x1b[2J", "\x1bc", "\x1b[H\x1b[J"];

    /// X41: alacritty blanks these rows without keeping them.
    #[test]
    fn x41_ed_0_from_the_top_left_moves_the_rows_in_use_into_history() {
        for clear in ["\x1b[H\x1b[J", "\x1b[1;1f\x1b[0J"] {
            let mut t = with_history(100, format!("a\r\nb{clear}").as_bytes());
            assert_live(&t, 2, ["", "", ""]);
            t.scroll(2);
            assert_eq!(rows(&t), ["a", "b", ""], "{clear:?}");
        }
    }

    #[test]
    fn x41_ed_0_from_anywhere_else_moves_nothing_into_history() {
        for (clear, left) in [
            ("\x1b[1;2H\x1b[J", ["a", "", ""]),
            ("\x1b[2;1H\x1b[J", ["aa", "", ""]),
            ("\x1b[H\x1b[B\x1b[J", ["aa", "", ""]),
            ("\x1b[H\x1b[C\x1b[J", ["a", "", ""]),
            ("\x1b[2;3r\x1b[?6h\x1b[H\x1b[J", ["aa", "", ""]),
            ("\x1b[H\x1b[?J", ["aa", "bb", "cc"]),
        ] {
            let t = with_history(100, format!("aa\r\nbb\r\ncc{clear}").as_bytes());
            assert_eq!(t.scroll_position(), (0, 0), "{clear:?}");
            assert_eq!(rows(&t), left, "{clear:?}");
        }
    }

    #[test]
    fn x41_ed_0_moves_every_row_whatever_the_scroll_region() {
        let t = with_history(100, b"a\r\nb\r\nc\x1b[2;3r\x1b[H\x1b[J");
        assert_live(&t, 3, ["", "", ""]);
    }

    #[test]
    fn x41_ed_0_keeps_a_scrolled_view_on_its_lines() {
        let mut t = with_history(100, TEN);
        t.scroll(3);
        let before = rows(&t);
        t.feed(b"\x1b[H\x1b[J");
        assert_eq!(t.scroll_position(), (6, 10));
        assert_eq!(rows(&t), before);
    }

    #[test]
    fn x41_ed_0_with_a_wrap_pending_at_the_top_left_is_no_clear() {
        let mut t = Terminal::new(Size::new(1, 3), Config { history: 100 });
        t.feed(b"a\r\nb\x1b[Hx\x1b[J");
        assert_eq!(t.scroll_position(), (0, 0));
        assert_eq!(rows(&t), ["x", "", ""]);
    }

    #[test]
    fn x41_ed_0_after_a_cup_or_hvp_home_is_a_clear_until_a_cell_is_written() {
        for home in [
            "\x1b[H",
            "\x1b[1;1f",
            "\x1b[H\x1b(B\x1b[0;44m\x0f",
            "\x1b[H\x1b[?25l\x1b[2 q",
            "\x1b[H\x1b]2;title\x07",
            "\x1b[H\x1b]2;title\x1b\\",
            "\x1b[H\r",
        ] {
            let t = with_history(100, format!("a\r\nb{home}\x1b[J").as_bytes());
            assert_eq!(t.scroll_position(), (0, 2), "{home:?}");
        }
        for other in [
            "\x1b[A\r",
            "\x1b[1G\x1b[1d",
            "\x1b[Hx\r",
            "\x1b[H\x1b[K",
            "\x1b[H\x1b#8",
            "\x1b[H\x1b[2;1H\x1b[A",
            "\x1b[2;2H\x1b[?6l",
            "\x1b[H\x1b7\x1b[?1049h\x1b[3;1H\x1b[?1049l\x1b8",
        ] {
            let t = with_history(100, format!("a\r\nb{other}\x1b[J").as_bytes());
            assert_eq!(t.scroll_position(), (0, 0), "{other:?}");
            assert_eq!(rows(&t), ["", "", ""], "{other:?}");
        }
    }

    /// X38: alacritty adds a blank line to an empty history, and counts a row
    /// of spaces that wrapped, or that were printed in a colour.
    #[test]
    fn x38_a_clear_moves_only_the_rows_down_to_the_last_that_shows_something() {
        for (bytes, lines) in [
            ("", 0),
            ("             ", 0),
            ("\x1b[3;1H\x1b[1;2;3;5;8m ", 0),
            ("\x1b[2;1H\x1b[32m ", 0),
            ("\x1b[3;1H\t", 0),
            ("             \r\nx", 3),
            ("\x1b[3;1H\x1b[4m ", 3),
            ("\x1b[3;1H\x1b[7m ", 3),
            ("\x1b[2;1H\x1b[9m ", 2),
            ("\x1b[2;1H\x1b[41m ", 2),
            ("\x1b[2;1H \u{301}", 2),
        ] {
            for clear in CLEARS {
                let t = with_history(100, format!("{bytes}{clear}").as_bytes());
                assert_eq!(t.scroll_position(), (0, lines), "{bytes:?} {clear:?}");
            }
        }
    }

    #[test]
    fn x38_rows_that_show_nothing_never_push_lines_out_of_a_full_history() {
        for spaces in ["", " ", "             ", "\x1b[32m             "] {
            for clear in CLEARS {
                let bytes = format!("old\r\n\r\n\r\n\x1b[H{spaces}{clear}");
                let mut t = with_history(1, bytes.as_bytes());
                t.scroll(1);
                assert_eq!(rows(&t), ["old", "", ""], "{spaces:?} {clear:?}");
            }
        }
    }

    #[test]
    fn the_alternate_screen_makes_no_history_and_hides_the_view() {
        let mut t = with_history(100, TEN);
        t.scroll(3);
        t.feed(b"\x1b[?1049h");
        assert_eq!(t.scroll_position(), (0, 0));
        assert!(t.cursor().visible);
        t.feed(b"x\r\ny\r\nz\r\n\x1b[2J\x1b[H\x1b[J\x1b[3J");
        t.scroll(1);
        t.reset_scroll();
        assert_eq!(t.scroll_position(), (0, 0));
        t.feed(b"\x1b[?1049l");
        assert_eq!(t.scroll_position(), (3, 7));
    }

    /// X37: alacritty drops the history on a reset; tmux keeps it.
    #[test]
    fn x37_reset_moves_the_rows_in_use_into_history() {
        let mut t = with_history(100, b"\x1b[31mone\x1b[m\r\ntwo\r\nthree\r\nfour\x1bc");
        assert_live(&t, 4, ["", "", ""]);
        t.scroll(4);
        assert_eq!(rows(&t), ["one", "two", "three"]);
        assert_eq!(cell(&t, 0, 0).fg, Color::Indexed(1));
        t.scroll(-3);
        assert_eq!(rows(&t), ["four", "", ""]);
    }

    #[test]
    fn x37_reset_returns_a_scrolled_view_to_the_live_screen() {
        let mut t = with_history(100, TEN);
        t.scroll(3);
        t.feed(b"\x1bc");
        assert_live(&t, 10, ["", "", ""]);
    }

    #[test]
    fn x37_reset_of_a_blank_screen_adds_no_history() {
        assert_live(&with_history(100, b"\x1bc"), 0, ["", "", ""]);
        assert_live(&with_history(100, b"a\r\nb\x1bc\x1bc"), 2, ["", "", ""]);
    }

    #[test]
    fn x37_reset_keeps_history_to_its_limit() {
        let mut t = with_history(4, TEN);
        t.feed(b"\x1bc");
        assert_live(&t, 4, ["", "", ""]);
        t.scroll(4);
        assert_eq!(rows(&t), ["g", "h", "i"]);
        assert_live(&with_history(0, b"a\r\nb\x1bc"), 0, ["", "", ""]);
    }

    #[test]
    fn x37_ed_3_after_a_reset_drops_the_history() {
        assert_live(&with_history(100, b"a\r\nb\x1bc\x1b[3J"), 0, ["", "", ""]);
    }

    #[test]
    fn x37_reset_on_the_alternate_screen_keeps_the_primary_screens_lines() {
        let mut t = with_history(100, TEN);
        t.scroll(3);
        t.feed(b"\x1b[?1049h\x1b[Halt\x1bc");
        assert!(!t.modes().alt_screen);
        assert_live(&t, 10, ["", "", ""]);
        t.scroll(3);
        assert_eq!(rows(&t), ["h", "i", "j"]);
    }

    #[test]
    fn x37_reset_during_a_synchronized_update_keeps_every_line() {
        let mut t = with_history(100, TEN);
        t.scroll(2);
        t.feed(b"\x1b[?2026h\r\nk\x1bc");
        assert!(!t.sync_open());
        assert_live(&t, 11, ["", "", ""]);
        t.feed(b"\x1b[?2026h");
        t.scroll(1);
        assert_eq!(rows(&t), ["k", "", ""]);
    }

    #[test]
    fn a_line_entering_history_keeps_only_its_cells_up_to_the_last_that_is_not_blank() {
        let t = with_history(100, b"ab\r\n\r\n\r\n");
        let oldest = &t.emulator().history.rows()[0];
        assert_eq!(oldest.cells.len(), 2);
        assert_eq!(oldest.cells.capacity(), 2);
    }

    #[test]
    fn trailing_cells_that_are_not_default_blanks_stay_in_history() {
        for bytes in [
            &b"a\x1b[41m \x1b[m"[..],
            b"a\x1b[1m \x1b[m",
            b"a\t",
            "a \u{301}".as_bytes(),
        ] {
            let t = with_history(100, &[bytes, b"\r\n\r\n\r\n"].concat());
            let oldest = &t.emulator().history.rows()[0];
            assert_ne!(oldest.cells[1], Cell::default(), "{bytes:?}");
            assert_eq!(oldest.cells.len(), 2, "{bytes:?}");
        }
    }

    #[test]
    fn a_line_that_wraps_keeps_its_last_cell_in_history() {
        let mut t = with_history(100, b"abc       def\r\n\r\n\r\n");
        let oldest = &t.emulator().history.rows()[0];
        assert_eq!(oldest.cells.len(), 10);
        assert!(oldest.wraps());
        t.resize(Size::new(20, 3));
        t.scroll(99);
        assert_eq!(text(&t, 0), "abc       def");
    }

    #[test]
    fn a_wrap_moved_off_the_last_column_does_not_join_lines_from_history() {
        let mut t = with_history(100, b"abcdefghijkl\x1b[1;1H\x1b[5P\x1b[3;1H\r\n\r\n\r\n");
        assert_eq!(t.emulator().history.rows()[0].cells.len(), 5);
        t.resize(Size::new(20, 3));
        t.scroll(99);
        assert_eq!(rows(&t), ["fghij", "kl", ""]);
    }

    #[test]
    fn a_scrolled_view_shows_a_short_line_padded_with_blanks() {
        let mut t = with_history(100, b"ab\r\n\r\n\r\n");
        t.scroll(1);
        assert_eq!(t.view_row(0).len(), 2);
        assert_eq!(cell(&t, 0, 9), &Cell::default());
        assert_eq!(text(&t, 0), "ab");
    }

    #[test]
    fn rows_pulled_back_from_history_are_full_width() {
        let mut t = Terminal::new(Size::new(10, 2), Config { history: 100 });
        t.feed(b"ab\r\ncd\r\nef");
        t.resize(Size::new(10, 4));
        t.feed(b"\x1b[1;10Hx");
        assert_eq!(text(&t, 0), "ab       x");
        assert_eq!(t.view_row(0).len(), 10);
    }

    #[test]
    fn a_line_pushed_during_a_freeze_is_trimmed_and_the_frozen_view_keeps_it() {
        let t = with_history(100, b"ab\x1b[?2026h\r\n\r\n\r\n");
        assert_eq!(t.emulator().history.rows()[0].cells.len(), 2);
        let frozen = t.view_row(0);
        assert_eq!(frozen.len(), 10);
        assert_eq!((frozen[0].ch, frozen[1].ch), ('a', 'b'));
    }

    #[test]
    fn padding_moved_off_the_last_column_stays_when_the_wide_character_below_goes() {
        let mut t = with_history(100, "abcdefghi中\x1b[1;1H\x1b[5P\x1b[3;1H\r\n".as_bytes());
        t.feed(b"\x1b[1;1Hx");
        t.resize(Size::new(4, 3));
        t.scroll(99);
        assert_eq!(rows(&t), ["fghi", "x", ""]);
    }

    #[test]
    fn a_row_past_the_bottom_of_a_scrolled_view_is_empty() {
        let mut t = with_history(100, TEN);
        t.scroll(2);
        assert_eq!(t.view_row(3).len(), 0);
    }
}
