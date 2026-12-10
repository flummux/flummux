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
    /// Whether the match is the current one, drawn over the others: the
    /// match a search put the cursor on while the cursor is still there,
    /// else the match holding the cursor.
    current: bool,
}

impl CopyMode {
    /// The matches of this copy mode's search with a cell on a view of
    /// `rows` rows, in the order they start; none before a search. They
    /// are the matches that do not overlap, left to right, and the match a
    /// search put the cursor on, which may overlap one of them. Only the
    /// rows on show, and as much of the rows around them as a match can
    /// reach into, are read.
    pub(in crate::copy) fn marks_on_show(&self, rows: u16) -> Vec<Mark> {
        let Some(searched) = &self.searched else {
            return Vec::new();
        };
        let needle = &searched.needle;
        let end = (self.top + usize::from(rows)).min(self.lines.len());
        let reach = needle.reach();
        let piece = Piece::build(self, self.top..end, reach, reach, needle.fold);
        let on_show = |&(start, last): &(Pos, Pos)| last.line >= self.top && start.line < end;
        let landed = self.landed().map(|l| piece.match_at(self, needle, l.at));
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
        if let Some((start, end)) = landed.flatten().filter(on_show) {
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
