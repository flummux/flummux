//! Copy mode: a cursor and a selection over a frozen copy of a pane's lines.
//!
//! Positions are lines of the copy, numbered from its oldest line of
//! history, and columns. The copy never changes, so a position stays on its
//! character whatever the pane's program writes meanwhile.

mod action;
#[cfg(test)]
mod hold_tests;
mod motion;
#[cfg(test)]
mod rect_tests;
mod search;
mod select;
#[cfg(test)]
mod tests;
mod text;
mod words;

use std::ops::Range;

use flummux_config::ModeKeys;
use flummux_protocol::{Cell, CellWidth, Cursor, CursorStyle, Size, Style, TermModes};

pub(crate) use action::{Acted, CopyLimits};
pub use action::{AfterCopy, AtCell, CopyAction, CopySource, CopyWhat, RectChange};
pub use motion::Motion;
pub use search::{CopySearch, SearchDirection, SearchText};
pub(crate) use search::{
    LastSearch, MAX_SEARCH_BYTES, SEARCH_BUDGET, SearchEnd, SearchLimits, SearchRun,
};
pub(crate) use select::Selection;

use self::select::Span;
use crate::render::{Look, restyle};
use crate::screen::{FrozenLines, Snapshot, push_row};

/// A place in the copy: a line, numbered from the oldest line of history,
/// and a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Pos {
    /// The line.
    pub(crate) line: usize,
    /// The column.
    pub(crate) col: u16,
}

/// What a copy-mode step needs to know besides the copy.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ctx<'a> {
    /// The pane's rows: the height of the view.
    pub(crate) rows: u16,
    /// Which keys are in use, which decides where a line's text lets the
    /// cursor rest.
    pub(crate) keys: ModeKeys,
    /// The characters that end a word.
    pub(crate) separators: &'a str,
}

/// A pane in copy mode: the frozen copy, the view onto it and the cursor.
#[derive(Debug, Clone)]
pub(crate) struct CopyMode {
    lines: FrozenLines,
    /// The copy's line on the view's top row.
    top: usize,
    cursor: Pos,
    selection: Option<Selection>,
    /// How many times a selection was started or dropped.
    selections: u64,
    rect: bool,
    exit_at_bottom: bool,
    searched: Option<search::Searched>,
}

/// Whether `cell` shows nothing: a space, a tab's blank or an empty cell.
/// The right half of a wide character belongs to its left half, and a cell
/// carrying a combining mark shows the mark, so neither is blank.
fn is_blank(cell: &Cell) -> bool {
    cell.width != CellWidth::WideSpacer
        && matches!(cell.ch, ' ' | '\t' | '\0')
        && cell.zerowidth.is_empty()
}

impl CopyMode {
    /// Copy mode over `lines` on a pane of `rows` rows, its view `offset`
    /// lines back from the bottom. At the bottom the cursor is where the
    /// pane's was; further back it is on the view's last row, at column 0.
    /// With `exit_at_bottom`, moving the view back to the bottom ends it.
    pub(crate) fn new(
        lines: FrozenLines,
        offset: usize,
        rows: u16,
        exit_at_bottom: bool,
    ) -> CopyMode {
        let max_top = lines.len().saturating_sub(usize::from(rows));
        let top = max_top - offset.min(max_top);
        let cursor = if top == max_top {
            let (line, col) = lines.cursor();
            Pos { line, col }
        } else {
            Pos {
                line: top + usize::from(rows) - 1,
                col: 0,
            }
        };
        let mut copy = CopyMode {
            lines,
            top,
            cursor,
            selection: None,
            selections: 0,
            rect: false,
            exit_at_bottom,
            searched: None,
        };
        copy.cursor = copy.clamped(copy.cursor, None);
        copy.fit(rows);
        copy
    }

    /// The cursor.
    pub(crate) fn cursor(&self) -> Pos {
        self.cursor
    }

    /// The copy's line on the view's top row.
    pub(crate) fn top(&self) -> usize {
        self.top
    }

    /// The place in the copy shown at column `col`, row `row` of a view of
    /// `rows` rows; a row past the view's last counts as its last. The
    /// column is not kept within the line: [`Self::move_to`] does that.
    pub(crate) fn pos_at(&self, col: u16, row: u16, rows: u16) -> Pos {
        let row = row.min(rows.saturating_sub(1));
        Pos {
            line: self.top + usize::from(row),
            col,
        }
    }

    /// The numbers of the scroll marker: how many lines the view is back
    /// from the bottom, and the most it can be back.
    pub(crate) fn position(&self, rows: u16) -> (usize, usize) {
        let max_top = self.max_top(rows);
        (max_top.saturating_sub(self.top), max_top)
    }

    /// Whether the view is at the bottom of the copy.
    pub(crate) fn at_bottom(&self, rows: u16) -> bool {
        self.top >= self.max_top(rows)
    }

    /// Whether moving the view back to the bottom ends copy mode.
    pub(crate) fn exit_at_bottom(&self) -> bool {
        self.exit_at_bottom
    }

    /// Moves the cursor to `pos`, kept within the copy and where the cursor
    /// may rest, and moves the view as little as needed to show it. A
    /// cursor that moves leaves where the last search put it or stopped.
    pub(crate) fn move_to(&mut self, pos: Pos, ctx: &Ctx<'_>) {
        let cursor = self.clamped(pos, Some(ctx.keys));
        if cursor != self.cursor {
            self.cursor = cursor;
            self.leave_search_place();
        }
        self.fit(ctx.rows);
    }

    /// Moves the view's top as little as needed for the cursor's line to
    /// show on a view of `rows` rows, with no blank rows below the copy's
    /// end: after a move, or after the pane is resized.
    pub(crate) fn fit(&mut self, rows: u16) {
        let rows = rows.max(1);
        self.top = self.top.min(self.max_top(rows));
        let rows = usize::from(rows);
        if self.cursor.line < self.top {
            self.top = self.cursor.line;
        } else if self.cursor.line >= self.top + rows {
            self.top = self.cursor.line + 1 - rows;
        }
    }

    /// The view as a pane of `size` shows it: each row cut or padded to the
    /// pane's width, the search's matches on show drawn in the look's match
    /// styles, the selection under `keys` over them in its `mode` style, and
    /// the cursor, in the terminal's default style and drawn only where the
    /// pane shows it. A cursor resting past the copy's last column is drawn on
    /// that column.
    pub(crate) fn snapshot(
        &self,
        size: Size,
        modes: TermModes,
        look: &Look,
        keys: ModeKeys,
    ) -> Snapshot {
        let span = self.span(keys);
        let marks = self.marks_on_show(size);
        let mut marks = marks.as_slice();
        let mut cells = Vec::with_capacity(size.area());
        for row in 0..usize::from(size.rows) {
            let line = self.top + row;
            let start = cells.len();
            push_row(&mut cells, self.lines.cells(line), size.cols);
            search::paint_marks(&mut cells[start..], line, &mut marks, look);
            if let Some(span) = &span {
                self.paint(&mut cells[start..], line, span, look.mode);
            }
        }
        let row = self.cursor.line.checked_sub(self.top);
        let row = row.and_then(|row| u16::try_from(row).ok());
        let row = row.filter(|&row| row < size.rows);
        let col = self.cursor.col.min(self.lines.cols().saturating_sub(1));
        Snapshot {
            size,
            cells,
            cursor: Cursor {
                row: row.unwrap_or(0),
                col,
                visible: row.is_some() && col < size.cols,
                style: CursorStyle::default(),
            },
            modes,
        }
    }

    /// Draws the cells of `row`, line `line` of the copy, that `span`
    /// selects in `style`. The right half of a wide character goes with its
    /// left half.
    fn paint(&self, row: &mut [Cell], line: usize, span: &Span, style: Style) {
        for (col, cell) in (0..=u16::MAX).zip(row.iter_mut()) {
            let col = self.off_spacer(line, col);
            if span.contains(Pos { line, col }) {
                restyle(cell, style);
            }
        }
    }

    /// The highest top: the view's top when it is at the bottom.
    fn max_top(&self, rows: u16) -> usize {
        self.lines.len().saturating_sub(usize::from(rows))
    }

    /// The copy's last line.
    fn last_line(&self) -> usize {
        self.lines.len().saturating_sub(1)
    }

    /// The columns of `line` up to the end of its text: just past its last
    /// cell that is not blank.
    fn text_len(&self, line: usize) -> u16 {
        let cells = self.lines.cells(line);
        let len = cells
            .iter()
            .rposition(|c| !is_blank(c))
            .map_or(0, |i| i + 1);
        u16::try_from(len).unwrap_or(u16::MAX)
    }

    /// The last column where the text of `line` lets the cursor rest: on the
    /// last character under vi keys, one past it under emacs keys. Past the
    /// copy's last column only under emacs keys on a line its text fills
    /// that does not wrap, so the line's last character can be selected:
    /// on a row that wraps, the next row's start is that place.
    fn last_col(&self, line: usize, keys: ModeKeys) -> u16 {
        let len = self.text_len(line);
        let cols = self.lines.cols();
        match keys {
            ModeKeys::Vi => len.saturating_sub(1),
            ModeKeys::Emacs if self.lines.wraps(line) => len.min(cols.saturating_sub(1)),
            ModeKeys::Emacs => len.min(cols),
        }
    }

    /// Whether there is a selection and the rectangle setting is on.
    fn selects_rect(&self) -> bool {
        self.selection.is_some() && self.rect
    }

    /// The last column the cursor may rest on in `line` now. While a
    /// rectangle is selected that is one past the copy's last column on
    /// every line, so that a short line does not narrow the rectangle;
    /// otherwise the text decides ([`Self::last_col`]).
    fn col_limit(&self, line: usize, keys: ModeKeys) -> u16 {
        if self.selects_rect() {
            self.lines.cols()
        } else {
            self.last_col(line, keys)
        }
    }

    /// `pos`, no further right than its line's text lets the cursor rest.
    fn within_text(&self, pos: Pos, keys: ModeKeys) -> Pos {
        Pos {
            col: pos.col.min(self.last_col(pos.line, keys)),
            ..pos
        }
    }

    /// Moves a cursor past its line's text back to where the text lets it
    /// rest, and one on the right half of a wide character to its left.
    fn return_to_text(&mut self, ctx: &Ctx<'_>) {
        let Pos { line, col } = self.within_text(self.cursor, ctx.keys);
        let col = self.off_spacer(line, col);
        self.move_to(Pos { line, col }, ctx);
    }

    /// `col` moved off the right half of a wide character onto its left.
    fn off_spacer(&self, line: usize, col: u16) -> u16 {
        let cells = self.lines.cells(line);
        let on_spacer = cells
            .get(usize::from(col))
            .is_some_and(|c| c.width == CellWidth::WideSpacer);
        if on_spacer {
            col.saturating_sub(1)
        } else {
            col
        }
    }

    /// `pos` kept within the copy and, given the keys, no further right than
    /// the cursor may rest. It is moved off the right half of a wide
    /// character, except while a rectangle is selected: a line of wide
    /// characters must not narrow the rectangle.
    fn clamped(&self, pos: Pos, keys: Option<ModeKeys>) -> Pos {
        let line = pos.line.min(self.last_line());
        let last = keys.map_or(self.lines.cols().saturating_sub(1), |keys| {
            self.col_limit(line, keys)
        });
        let col = pos.col.min(last);
        let col = if self.selects_rect() {
            col
        } else {
            self.off_spacer(line, col)
        };
        Pos { line, col }
    }

    /// The lines of the logical line `line` is on: the run of lines joined
    /// by wrapping.
    fn logical(&self, line: usize) -> Range<usize> {
        let mut start = line.min(self.last_line());
        while start > 0 && self.lines.wraps(start - 1) {
            start -= 1;
        }
        let mut end = line.min(self.last_line());
        while end < self.last_line() && self.lines.wraps(end) {
            end += 1;
        }
        start..end + 1
    }
}
