//! The matches of this copy mode's search that show on the view, and how
//! they are drawn.

use flummux_protocol::Cell;

use super::piece::Piece;
use crate::copy::{CopyMode, Pos, restyle};
use crate::render::Look;

/// A match on show: its first cell and the cell just past its last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::copy) struct Mark {
    start: Pos,
    end: Pos,
    /// Whether the match holds where the next search starts
    /// (`CopyMode::search_origin`): the match a search put the cursor on
    /// while the cursor is still there, else the match holding the cursor.
    current: bool,
}

impl CopyMode {
    /// The matches of this copy mode's search with a cell on a view of
    /// `rows` rows, left to right, none overlapping; none before a search.
    /// Only the rows on show, and as much of the rows around them as a
    /// match can reach into, are read.
    pub(in crate::copy) fn marks_on_show(&self, rows: u16) -> Vec<Mark> {
        let Some(searched) = &self.searched else {
            return Vec::new();
        };
        let needle = &searched.needle;
        let end = (self.top + usize::from(rows)).min(self.lines.len());
        let reach = needle.reach();
        let piece = Piece::build(self, self.top..end, reach, reach, needle.fold);
        let origin = self.search_origin();
        piece
            .spans(self, needle)
            .filter(|(start, last)| last.line >= self.top && start.line < end)
            .map(|(start, end)| Mark {
                start,
                end,
                current: start <= origin && origin < end,
            })
            .collect()
    }
}

/// Draws the cells of `row`, line `line` of the copy, that `marks` cover,
/// in the look's match styles. `marks` are the marks not yet passed: the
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
    for mark in marks.iter().take_while(|mark| mark.start.line <= line) {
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
