//! The matches of this copy mode's search that show on the view, how they
//! are drawn, and which of them a copy takes.

use flummux_protocol::{Cell, MAX_ZEROWIDTH, Size};

use super::MAX_SEARCH_BYTES;
use super::piece::{Needle, Piece};
use crate::copy::{CopyMode, Pos, restyle};
use crate::model::AgentId;
use crate::render::Look;

/// The most bytes one character takes.
const CHAR_BYTES: usize = 4;

/// The most bytes of text one cell gives: a character and its marks.
const CELL_BYTES: usize = (1 + MAX_ZEROWIDTH) * CHAR_BYTES;

/// What the highlight pass of a view of `size` may cost, in a search
/// budget's bytes, before it reads no further row: what its rows and a
/// match's reach on either side cost at most when the copy is no wider than
/// the view, so it runs out only on a copy frozen wider than the pane it
/// now shows in.
pub(super) fn highlight_budget(size: Size) -> usize {
    let row = CELL_BYTES * usize::from(size.cols) + 1;
    let reach = (MAX_SEARCH_BYTES - 1) * CHAR_BYTES;
    (usize::from(size.rows) + 2) * row + 2 * reach
}

/// A match on show: its first cell and the cell just past its last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::copy) struct Mark {
    start: Pos,
    end: Pos,
    /// Whether the match is the current one, drawn over the others: the
    /// match a search put the cursor on while the cursor is still there,
    /// else the match holding the cursor.
    current: bool,
}

impl CopyMode {
    /// The matches of this copy mode's search with a cell on a view of
    /// `size`, in the order they start; none before a search. They are the
    /// matches that do not overlap, left to right, and the match a search
    /// put the cursor on, which may overlap one of them. Only the rows on
    /// show, and as much of the rows around them as a match can reach into,
    /// are read, within [`highlight_budget`]: where it runs out, the rows
    /// after are not marked, but the match the search put the cursor on
    /// still is.
    pub(in crate::copy) fn marks_on_show(&self, size: Size) -> Vec<Mark> {
        let Some(searched) = &self.searched else {
            return Vec::new();
        };
        let needle = &searched.needle;
        let end = (self.top + usize::from(size.rows)).min(self.lines.len());
        let piece = self.view_piece(needle, size);
        let on_show = |&(start, last): &(Pos, Pos)| last.line >= self.top && start.line < end;
        let landed = self
            .landed()
            .and_then(|l| self.landed_span(&piece, needle, l.at));
        let cursor = self.cursor;
        let mut marks: Vec<Mark> = piece
            .spans(self, needle)
            .filter(on_show)
            .map(|(start, end)| Mark {
                start,
                end,
                current: landed.is_none() && start <= cursor && cursor < end,
            })
            .collect();
        if let Some((start, end)) = landed.filter(on_show) {
            let at = marks.partition_point(|m| m.start < start);
            match marks.get_mut(at).filter(|m| m.start == start) {
                Some(mark) => mark.current = true,
                None => marks.insert(
                    at,
                    Mark {
                        start,
                        end,
                        current: true,
                    },
                ),
            }
        }
        marks
    }

    /// The match a copy of the selection takes when nothing is selected, on
    /// a view of `rows` rows, as its first cell and the cell just past its
    /// last: the current match, or else the one that ends just before the
    /// cursor. `agent` is who copies, `None` for a person; an agent that may
    /// not repeat the search gets none. The view is read at
    /// the copy's own width, where [`highlight_budget`] never runs out, so a
    /// match is found also on a row that a narrowed pane draws unmarked.
    pub(in crate::copy) fn match_to_copy(
        &self,
        rows: u16,
        agent: Option<AgentId>,
    ) -> Option<(Pos, Pos)> {
        self.last_search().filter(|s| s.repeatable_by(agent))?;
        let marks = self.marks_on_show(Size::new(self.lines.cols(), rows));
        let current = marks.iter().find(|mark| mark.current);
        current
            .or_else(|| marks.iter().find(|mark| self.is_just_past(mark.end)))
            .map(|mark| (mark.start, mark.end))
    }

    /// Whether the cursor is on the first cell after a match that ends at
    /// `end`: `end` itself, or the next row's first cell where the match
    /// ends its row's last column.
    fn is_just_past(&self, end: Pos) -> bool {
        let next_row = Pos {
            line: end.line + 1,
            col: 0,
        };
        self.cursor == end || (end.col >= self.lines.cols() && self.cursor == next_row)
    }

    /// The text the highlight pass of a view of `size` finds `needle` in:
    /// the rows on show and as much of the rows around them as a match can
    /// reach into, within [`highlight_budget`].
    pub(super) fn view_piece(&self, needle: &Needle, size: Size) -> Piece {
        let end = (self.top + usize::from(size.rows)).min(self.lines.len());
        let reach = needle.reach();
        let budget = highlight_budget(size);
        Piece::build_within(self, self.top..end, reach, reach, needle.fold, budget)
    }

    /// The cells of the match of `needle` a search landed on at `at`:
    /// found in `piece`, or, when the piece stopped short of it, in the
    /// match's own row and what it reaches into, so it is drawn however
    /// the budget went.
    fn landed_span(&self, piece: &Piece, needle: &Needle, at: Pos) -> Option<(Pos, Pos)> {
        piece.match_at(self, needle, at).or_else(|| {
            let row = at.line..at.line + 1;
            let own = piece
                .stopped()
                .then(|| Piece::build(self, row, 0, needle.reach(), needle.fold))?;
            own.match_at(self, needle, at)
        })
    }
}

/// Draws the cells of `row`, line `line` of the copy, that `marks` cover,
/// in the look's match styles, the current one over any it overlaps.
/// `marks` are the marks not yet passed: the
/// ones that end before `line` are dropped from them, so drawing the rows
/// of a view top to bottom walks the marks once.
pub(in crate::copy) fn paint_marks(
    row: &mut [Cell],
    line: usize,
    marks: &mut &[Mark],
    look: &Look,
) {
    let passed = marks
        .iter()
        .position(|mark| mark.end.line >= line)
        .unwrap_or(marks.len());
    *marks = &marks[passed..];
    let on_line = || marks.iter().take_while(|mark| mark.start.line <= line);
    let current = on_line().filter(|mark| mark.current);
    for mark in on_line().filter(|mark| !mark.current).chain(current) {
        let from = if mark.start.line == line {
            usize::from(mark.start.col)
        } else {
            0
        };
        let to = if mark.end.line == line {
            usize::from(mark.end.col)
        } else {
            row.len()
        };
        let style = if mark.current {
            &look.copy_current_match
        } else {
            &look.copy_match
        };
        let to = to.min(row.len());
        for cell in &mut row[from.min(to)..to] {
            restyle(cell, style);
        }
    }
}
