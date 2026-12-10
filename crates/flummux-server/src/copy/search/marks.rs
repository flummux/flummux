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
    /// Whether the match holds the cursor, or is the one a search put the
    /// cursor on.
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
            .all(needle)
            .map(|at| piece.cells_of(self, at, needle))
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
/// in the look's match styles.
pub(in crate::copy) fn paint_marks(row: &mut [Cell], line: usize, marks: &[Mark], look: &Look) {
    for mark in marks {
        if mark.start.line > line || mark.end.line < line {
            continue;
        }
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
