//! A cell followed while lines move. A mark never changes where lines go.

/// Where a followed cell is while lines move.
#[derive(Debug, Clone, Copy)]
pub(super) enum Mark {
    /// `col` cells into input line `line`, not reached yet.
    Ahead { line: usize, col: usize },
    /// `col` cells into the line being split.
    On(usize),
    /// `col` cells into the fragment carried onto the next line.
    Carried(usize),
    /// At column `col` of output row `row`; a column past the last one is
    /// right of the row's cells.
    At { row: usize, col: usize },
    /// On a row that was cut from the bottom of the screen (X53).
    Cut,
}

impl Mark {
    /// Input line `index` has landed, its cell `col` on the output row and
    /// column `place(col)`: a mark on that line goes with it.
    pub(super) fn landed(&mut self, index: usize, place: impl Fn(usize) -> (usize, usize)) {
        if let Mark::Ahead { line, col } = *self
            && line == index
        {
            let (row, col) = place(col);
            *self = Mark::At { row, col };
        }
    }

    /// Input line `index` is about to be split, with a carried fragment of
    /// `front_len` cells before it: a mark on either is on it now.
    pub(super) fn entered(&mut self, index: usize, front_len: usize) {
        *self = match *self {
            Mark::Carried(col) => Mark::On(col),
            Mark::Ahead { line, col } if line == index => Mark::On(front_len + col),
            mark => mark,
        };
    }

    /// Output row `row` took the first `kept` cells of the line being
    /// split: a mark on the line is on that row, or that many cells nearer.
    pub(super) fn split(&mut self, row: usize, kept: usize) {
        if let Mark::On(col) = *self {
            *self = if col < kept {
                Mark::At { row, col }
            } else {
                Mark::On(col - kept)
            };
        }
    }

    /// The rest of the line being split was carried onto the next line.
    pub(super) fn carried(&mut self) {
        if let Mark::On(col) = *self {
            *self = Mark::Carried(col);
        }
    }

    /// Output row `row` and those under it were cut: a mark on one of them
    /// has no cell any more, unless `blank` says that the row showed nothing.
    pub(super) fn cut_from(&mut self, row: usize, blank: impl Fn(usize) -> bool) {
        if let Mark::At { row: at, .. } = *self
            && at >= row
            && !blank(at)
        {
            *self = Mark::Cut;
        }
    }

    /// The output row and column, or `None` for a cell on a line that was
    /// dropped unsplit or on a row that was cut.
    pub(super) fn output_cell(self) -> Option<(usize, usize)> {
        match self {
            Mark::At { row, col } => Some((row, col)),
            Mark::Ahead { .. } | Mark::On(_) | Mark::Carried(_) | Mark::Cut => None,
        }
    }
}
