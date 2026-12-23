//! The text of some rows of the copy, with the cell of each character, and
//! the plain-text matches in it.

use std::ops::Range;

use flummux_protocol::CellWidth;

use super::{SearchDirection, SearchText};
use crate::copy::text::cell_chars;
use crate::copy::{CopyMode, Pos};

/// `c` without case: its lowercase when that is one character, else `c`,
/// so folding never changes how many characters a text has.
pub(super) fn fold(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

/// The characters of `line` as a copy gives them, each with its cell, and
/// a newline when the row does not wrap.
fn row_chars(copy: &CopyMode, line: usize) -> impl Iterator<Item = (char, Pos)> + '_ {
    let cells = copy.lines.cells(line);
    let end = copy.row_end(line);
    let shown = &cells[..usize::from(end).min(cells.len())];
    let chars = (0..=u16::MAX)
        .zip(shown)
        .flat_map(move |(col, cell)| cell_chars(cell).map(move |ch| (ch, Pos { line, col })));
    let newline = (!copy.lines.wraps(line)).then_some(('\n', Pos { line, col: end }));
    chars.chain(newline)
}

/// What a search looks for, folded when the search ignores case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Needle {
    /// The text, folded when `fold` is set.
    pub(super) text: String,
    /// Whether case is ignored: the text has no uppercase letter.
    pub(super) fold: bool,
    /// How many characters the text has.
    pub(super) chars: usize,
}

impl Needle {
    /// The needle for `text`, ignoring case when it has no uppercase
    /// letter.
    pub(super) fn new(text: &SearchText) -> Needle {
        let raw = text.as_str();
        let fold_case = !raw.chars().any(char::is_uppercase);
        let text: String = if fold_case {
            raw.chars().map(fold).collect()
        } else {
            raw.to_owned()
        };
        Needle {
            chars: text.chars().count(),
            text,
            fold: fold_case,
        }
    }

    /// How many characters a match runs past its first.
    pub(super) fn reach(&self) -> usize {
        self.chars.saturating_sub(1)
    }
}

/// The text of some rows of the copy as a copy gives it, folded when the
/// needle folds, with the cell of every character.
#[derive(Debug, Clone, Default)]
pub(super) struct Piece {
    /// The text.
    pub(super) text: String,
    /// The byte offset and the cell of each character, in order.
    at: Vec<(usize, Pos)>,
    /// The bytes of the rows the piece was built for, between the lead and
    /// the tail.
    own: Range<usize>,
    /// How many cells were read to build it: every cell of each row, as
    /// finding where a row's text ends may read them all.
    cells: usize,
    /// How many bytes of text were built for it, counting those the lead
    /// and the tail built and then cut off.
    built: usize,
    /// Whether its budget ran out before its last row or its tail.
    stopped: bool,
}

impl Piece {
    /// The text of `rows` in reading order, after at most `lead`
    /// characters of the rows before them that wrap into them and before at
    /// most `tail` characters of the rows after them while the rows wrap.
    /// Rows joined by wrapping are joined with nothing; a row that does not
    /// wrap ends with a newline.
    pub(super) fn build(
        copy: &CopyMode,
        rows: Range<usize>,
        lead: usize,
        tail: usize,
        fold: bool,
    ) -> Piece {
        Piece::build_within(copy, rows, lead, tail, fold, usize::MAX)
    }

    /// [`Piece::build`], reading no further row and no tail once the piece
    /// has cost more than `budget`, so it costs at most `budget`, one row
    /// and `tail` characters more.
    pub(super) fn build_within(
        copy: &CopyMode,
        rows: Range<usize>,
        lead: usize,
        tail: usize,
        fold: bool,
        budget: usize,
    ) -> Piece {
        let end = rows.end.min(copy.lines.len());
        let mut piece = Piece::lead(copy, rows.start.min(end), lead, fold);
        let start = piece.text.len();
        let mut line = rows.start;
        while line < end && piece.cost() <= budget {
            piece.push_row(copy, line, fold);
            line += 1;
        }
        piece.own = start..piece.text.len();
        piece.stopped = line < end || piece.cost() > budget;
        if !piece.stopped {
            piece.push_tail(copy, end, tail, fold);
        }
        piece
    }

    /// The last `lead` characters of the rows that wrap into `first`,
    /// walking back a row at a time only until it has that many, so no more
    /// than `lead` characters and one row are read, each row once.
    fn lead(copy: &CopyMode, first: usize, lead: usize, fold: bool) -> Piece {
        let mut rows = Vec::new();
        let mut start = first;
        let mut gathered = 0;
        while start > 0 && gathered < lead && copy.lines.wraps(start - 1) {
            start -= 1;
            let mut row = Piece::default();
            row.push_row(copy, start, fold);
            gathered += row.at.len();
            rows.push(row);
        }
        let mut piece = Piece::default();
        for row in rows.into_iter().rev() {
            piece.append(row);
        }
        let cut = piece.at.len().saturating_sub(lead);
        let byte = piece.at.get(cut).map_or(piece.text.len(), |a| a.0);
        piece.text.drain(..byte);
        piece.at.drain(..cut);
        for a in &mut piece.at {
            a.0 -= byte;
        }
        piece
    }

    /// At most `tail` characters of the rows from `next` on, while the row
    /// before each wraps, walking at most `tail` rows.
    fn push_tail(&mut self, copy: &CopyMode, next: usize, tail: usize, fold: bool) {
        let limit = self.at.len() + tail;
        let mut line = next;
        while line > 0
            && line < copy.lines.len()
            && line - next < tail
            && self.at.len() < limit
            && copy.lines.wraps(line - 1)
        {
            self.push_row(copy, line, fold);
            line += 1;
        }
        if let Some(&(byte, _)) = self.at.get(limit) {
            self.text.truncate(byte);
            self.at.truncate(limit);
        }
    }

    /// Appends the text of `line`, and a newline when it does not wrap.
    fn push_row(&mut self, copy: &CopyMode, line: usize, fold: bool) {
        self.cells += copy.lines.cells(line).len();
        for (ch, pos) in row_chars(copy, line) {
            self.push(ch, pos, fold);
        }
    }

    /// Appends `other`, a piece of the rows after this one's.
    fn append(&mut self, other: Piece) {
        let offset = self.text.len();
        self.text.push_str(&other.text);
        let at = other.at.into_iter().map(|(byte, pos)| (byte + offset, pos));
        self.at.extend(at);
        self.cells += other.cells;
        self.built += other.built;
    }

    fn push(&mut self, ch: char, pos: Pos, fold_case: bool) {
        let ch = if fold_case { fold(ch) } else { ch };
        self.at.push((self.text.len(), pos));
        self.text.push(ch);
        self.built += ch.len_utf8();
    }

    /// How many bytes the text has.
    pub(super) fn len(&self) -> usize {
        self.text.len()
    }

    /// The work building the piece took, in a search budget's bytes: the
    /// bytes of text built for it, kept or cut off, or the cells read for it
    /// when they are more, so rows with little text on them cost what
    /// reading them did.
    pub(super) fn cost(&self) -> usize {
        self.built.max(self.cells)
    }

    /// Whether the budget it was built within ran out before its last row
    /// or its tail, so a match may be missing from it.
    pub(super) fn stopped(&self) -> bool {
        self.stopped
    }

    /// The bytes of the rows the piece was built for.
    pub(super) fn own(&self) -> Range<usize> {
        self.own.clone()
    }

    /// The byte of the first character at or after `pos`; the text's
    /// length when there is none.
    pub(super) fn byte_at(&self, pos: Pos) -> usize {
        let i = self.at.partition_point(|a| a.1 < pos);
        self.at.get(i).map_or(self.text.len(), |a| a.0)
    }

    /// The cell of the character at `byte`, or of the last character when
    /// `byte` is past them.
    pub(super) fn pos_of(&self, byte: usize) -> Pos {
        self.pos_at(self.at.partition_point(|a| a.0 < byte))
    }

    fn pos_at(&self, i: usize) -> Pos {
        self.at
            .get(i)
            .or(self.at.last())
            .map_or(Pos { line: 0, col: 0 }, |a| a.1)
    }

    /// The first match of `needle` that starts in `from..to` going
    /// `direction`: the first going down, the last going up.
    pub(super) fn match_in(
        &self,
        needle: &Needle,
        from: usize,
        to: usize,
        direction: SearchDirection,
    ) -> Option<usize> {
        let window = self.window(needle, from, to)?;
        let found = match direction {
            SearchDirection::Down => window.find(&needle.text),
            SearchDirection::Up => window.rfind(&needle.text),
        };
        found.map(|i| i + from)
    }

    /// The text from `from` to where a match starting before `to` ends at
    /// the latest; `None` when that is empty.
    fn window(&self, needle: &Needle, from: usize, to: usize) -> Option<&str> {
        let mut end = self
            .len()
            .min(to.saturating_add(needle.text.len()).saturating_sub(1));
        while !self.text.is_char_boundary(end) {
            end -= 1;
        }
        (from < end && self.text.is_char_boundary(from)).then(|| &self.text[from..end])
    }

    /// The starts of the matches of `needle` that do not overlap, left to
    /// right.
    pub(super) fn all<'a>(&'a self, needle: &'a Needle) -> impl Iterator<Item = usize> + 'a {
        self.text
            .match_indices(needle.text.as_str())
            .map(|(i, _)| i)
    }

    /// The first cell of each match of `needle` that does not overlap, left
    /// to right, and the cell just past its last: a wide last character
    /// covers two columns, or one in a copy of a one-column screen (X2).
    /// One walk of the characters serves every match.
    pub(super) fn spans<'a>(
        &'a self,
        copy: &'a CopyMode,
        needle: &'a Needle,
    ) -> impl Iterator<Item = (Pos, Pos)> + 'a {
        let mut i = 0;
        self.all(needle).map(move |start| {
            while self.at.get(i).is_some_and(|a| a.0 < start) {
                i += 1;
            }
            self.span_of(copy, needle, i)
        })
    }

    /// The first cell and the cell just past the last of the match of
    /// `needle` that starts at `pos`, if one does in the piece: at any of
    /// the characters of that cell, as a combining mark may begin it.
    pub(super) fn match_at(
        &self,
        copy: &CopyMode,
        needle: &Needle,
        pos: Pos,
    ) -> Option<(Pos, Pos)> {
        let first = self.at.partition_point(|a| a.1 < pos);
        let i = (first..self.at.len())
            .take_while(|&i| self.at[i].1 == pos)
            .find(|&i| self.text[self.at[i].0..].starts_with(needle.text.as_str()))?;
        Some(self.span_of(copy, needle, i))
    }

    /// The first cell and the cell just past the last of the match of
    /// `needle` whose first character is the `i`th.
    fn span_of(&self, copy: &CopyMode, needle: &Needle, i: usize) -> (Pos, Pos) {
        let last = self.pos_at(i + needle.reach());
        let spacer_follows = copy
            .lines
            .cells(last.line)
            .get(usize::from(last.col) + 1)
            .is_some_and(|c| c.width == CellWidth::WideSpacer);
        let end = Pos {
            line: last.line,
            col: last.col.saturating_add(if spacer_follows { 2 } else { 1 }),
        };
        (self.pos_at(i), end)
    }
}
