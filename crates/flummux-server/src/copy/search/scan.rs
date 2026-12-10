//! A search's walk through the copy, piece by piece, that can stop when
//! its budget is spent and go on later.

use std::ops::Range;

use super::SearchDirection;
use super::piece::{Needle, Piece};
use crate::copy::{CopyMode, Pos};

/// How many rows of the copy one piece holds.
const PIECE_ROWS: usize = 64;

/// Where a search is in its walk: from `origin` to one end of the copy,
/// then, once `wrapped`, from the other end back to `origin`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Scan {
    origin: Pos,
    direction: SearchDirection,
    wrapped: bool,
    /// The row the next piece starts at going down, or ends before going
    /// up.
    next: usize,
}

/// What one call of [`CopyMode::run_scan`] came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    /// A match starts at this cell.
    Found(Pos),
    /// The walk is over with no match.
    Absent,
    /// The budget ran out; the walk goes on from here.
    Stopped(Scan),
}

impl Scan {
    /// A walk from `origin` going `direction`.
    pub(super) fn new(origin: Pos, direction: SearchDirection) -> Scan {
        let next = match direction {
            SearchDirection::Down => origin.line,
            SearchDirection::Up => origin.line + 1,
        };
        Scan {
            origin,
            direction,
            wrapped: false,
            next,
        }
    }

    /// Which way the walk goes.
    pub(super) fn direction(&self) -> SearchDirection {
        self.direction
    }

    /// Whether this part of the walk takes matches after `origin` (going
    /// down before the wrap, or up after it) rather than before.
    fn after_origin(&self) -> bool {
        (self.direction == SearchDirection::Down) != self.wrapped
    }

    /// The rows this part of the walk covers.
    fn span(&self, lines: usize) -> Range<usize> {
        if self.after_origin() {
            self.origin.line..lines
        } else {
            0..self.origin.line + 1
        }
    }

    /// The rows of the next piece; `None` when this part is done.
    fn piece_rows(&self, lines: usize) -> Option<Range<usize>> {
        let span = self.span(lines);
        match self.direction {
            SearchDirection::Down => {
                (self.next < span.end).then(|| self.next..(self.next + PIECE_ROWS).min(span.end))
            }
            SearchDirection::Up => (self.next > span.start)
                .then(|| self.next.saturating_sub(PIECE_ROWS).max(span.start)..self.next),
        }
    }

    /// The walk past the piece of `rows`.
    fn advanced(self, rows: &Range<usize>) -> Scan {
        let next = match self.direction {
            SearchDirection::Down => rows.end,
            SearchDirection::Up => rows.start,
        };
        Scan { next, ..self }
    }

    /// The walk from the other end of a copy of `lines` lines.
    fn wrapped(self, lines: usize) -> Scan {
        let next = match self.direction {
            SearchDirection::Down => 0,
            SearchDirection::Up => lines,
        };
        Scan {
            wrapped: true,
            next,
            ..self
        }
    }

    /// The match this part of the walk takes in `piece`: the first going
    /// down, the last going up, among the starts on the piece's own rows on
    /// the right side of `origin`.
    fn find(&self, piece: &Piece, needle: &Needle) -> Option<usize> {
        let own = piece.own();
        let cut = match self.direction {
            SearchDirection::Down => piece.byte_at(Pos {
                col: self.origin.col.saturating_add(1),
                ..self.origin
            }),
            SearchDirection::Up => piece.byte_at(self.origin),
        };
        let (from, to) = if self.after_origin() {
            (cut.max(own.start), own.end)
        } else {
            (own.start, cut.min(own.end))
        };
        piece.match_in(needle, from, to, self.direction)
    }
}

impl CopyMode {
    /// Walks `scan` on until a match, its end, or, after its first piece, a
    /// spent `budget`, which each piece costs [`Piece::cost`]. Wraps to the other end with
    /// `wrap`. A walk that already wrapped is over when `wrap` is off: it
    /// wrapped only after reading every row past its origin, so a fresh walk
    /// without `wrap` would find nothing either.
    pub(super) fn run_scan(
        &self,
        mut scan: Scan,
        needle: &Needle,
        wrap: bool,
        budget: &mut usize,
    ) -> Step {
        let lines = self.lines.len();
        let mut first = true;
        loop {
            if scan.wrapped && !wrap {
                return Step::Absent;
            }
            let Some(rows) = scan.piece_rows(lines) else {
                if scan.wrapped || !wrap {
                    return Step::Absent;
                }
                scan = scan.wrapped(lines);
                continue;
            };
            if !first && *budget == 0 {
                return Step::Stopped(scan);
            }
            first = false;
            let piece = Piece::build(self, rows.clone(), 0, needle.reach(), needle.fold);
            *budget = budget.saturating_sub(piece.cost());
            if let Some(byte) = scan.find(&piece, needle) {
                return Step::Found(piece.pos_of(byte));
            }
            scan = scan.advanced(&rows);
        }
    }
}
