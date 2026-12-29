//! Copy mode's word and space motions, and the runs of cells they move over.
//!
//! The places scanned are the cells of each line plus, after a line that
//! does not wrap, one place past its last cell that stands for the line's
//! end. That place is blank, so a run never crosses a line end, while a run
//! goes on across a wrapped row.

use flummux_config::ModeKeys;
use flummux_protocol::CellWidth;

use super::{CopyMode, Ctx, Pos, is_blank};

/// The class of a cell, which decides where a run of cells ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Class {
    /// A space, a tab's blank, an empty cell or the end of a line.
    Blank,
    /// A character listed in `word-separators`.
    Separator,
    /// Any other character.
    Word,
}

/// How cells are told apart: words and separators, or just blank and not
/// blank.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Classes<'a> {
    /// Words, separated by the characters given.
    Words(&'a str),
    /// Blank and not blank.
    Spaces,
}

impl CopyMode {
    /// The class of the cell at `pos`. The right half of a wide character
    /// has its left half's class; past a row's cells is blank.
    pub(super) fn class_at(&self, pos: Pos, classes: Classes<'_>) -> Class {
        let cells = self.lines.cells(pos.line);
        let col = usize::from(pos.col);
        let Some(mut cell) = cells.get(col) else {
            return Class::Blank;
        };
        if cell.width == CellWidth::WideSpacer {
            cell = col
                .checked_sub(1)
                .and_then(|c| cells.get(c))
                .unwrap_or(cell);
        }
        if is_blank(cell) {
            return Class::Blank;
        }
        match classes {
            Classes::Words(separators) if separators.contains(cell.ch) => Class::Separator,
            Classes::Words(_) | Classes::Spaces => Class::Word,
        }
    }

    /// Moves to the start of the next run (`to_end` false) or to the end of
    /// a run that is not blank: under vi keys, on the last cell of the next
    /// one; under emacs keys, one past the last cell of the one under the
    /// cursor, or of the next one from a blank. With no further run it stops
    /// where the text ends; a rectangle's cursor already past that stays put.
    pub(super) fn word_forward(&mut self, classes: Classes<'_>, to_end: bool, ctx: &Ctx<'_>) {
        let from = self.cursor;
        let to = if to_end {
            let next = match ctx.keys {
                ModeKeys::Vi => self.step_char(from),
                ModeKeys::Emacs => Some(from),
            };
            let Some(next) = next else {
                return;
            };
            let end = self.run_edge(self.skip_blanks(next, classes, true), classes, true);
            match ctx.keys {
                ModeKeys::Vi => end,
                ModeKeys::Emacs => self.after(end),
            }
        } else {
            let from = self.within_text(from, ctx.keys);
            let past = if self.class_at(from, classes) == Class::Blank {
                from
            } else {
                let end = self.run_edge(from, classes, true);
                self.step(end, true).unwrap_or(end)
            };
            self.skip_blanks(past, classes, true)
        };
        let to = self.within_text(to, ctx.keys).max(self.cursor);
        self.move_to(to, ctx);
    }

    /// Moves back at least one place, past blanks, to the start of the run
    /// found there.
    pub(super) fn word_back(&mut self, classes: Classes<'_>, ctx: &Ctx<'_>) {
        let Some(back) = self.step(self.cursor, false) else {
            return;
        };
        let start = self.run_edge(self.skip_blanks(back, classes, false), classes, false);
        self.move_to(start, ctx);
    }

    /// The first and last cells of the run under `pos`, within its lines'
    /// cells: the hook a double click selects a word with.
    pub(crate) fn run_at(&self, pos: Pos, classes: Classes<'_>) -> (Pos, Pos) {
        (
            self.run_edge(pos, classes, false),
            self.run_edge(pos, classes, true),
        )
    }

    /// The place after `pos`, or `pos` at the copy's end: where an emacs
    /// selection that ends on `pos`'s cell stops. A line's end place has no
    /// cell, so a selection ending there stops there.
    pub(super) fn after(&self, pos: Pos) -> Pos {
        if self.at_line_end(pos) {
            return pos;
        }
        self.step(pos, true).unwrap_or(pos)
    }

    /// Whether `pos` is past the last cell of a line that does not wrap.
    fn at_line_end(&self, pos: Pos) -> bool {
        !self.lines.wraps(pos.line) && pos.col >= self.row_len(pos.line)
    }

    /// How many cells line `line` has.
    pub(super) fn row_len(&self, line: usize) -> u16 {
        u16::try_from(self.lines.cells(line).len()).unwrap_or(u16::MAX)
    }

    /// The place after `pos` going forward, past the right half of a wide
    /// character, if the copy goes on.
    fn step_char(&self, pos: Pos) -> Option<Pos> {
        let next = self.step(pos, true)?;
        let cells = self.lines.cells(next.line);
        match cells.get(usize::from(next.col)) {
            Some(cell) if cell.width == CellWidth::WideSpacer => self.step(next, true),
            _ => Some(next),
        }
    }

    /// The place after `pos` (`forward`) or before it, if the copy goes on.
    fn step(&self, pos: Pos, forward: bool) -> Option<Pos> {
        let Pos { line, col } = pos;
        if forward {
            let len = self.row_len(line);
            if col.saturating_add(1) < len {
                Some(Pos { line, col: col + 1 })
            } else if col < len && !self.lines.wraps(line) {
                Some(Pos { line, col: len })
            } else {
                (line < self.last_line()).then(|| Pos {
                    line: line + 1,
                    col: 0,
                })
            }
        } else if col > 0 {
            Some(Pos { line, col: col - 1 })
        } else {
            let line = line.checked_sub(1)?;
            let len = self.row_len(line);
            let col = if self.lines.wraps(line) {
                len.saturating_sub(1)
            } else {
                len
            };
            Some(Pos { line, col })
        }
    }

    /// The furthest place from `pos`, going `forward` or back, in the run
    /// under `pos`, never past a line's last cell, and nothing from a line's
    /// end place.
    fn run_edge(&self, pos: Pos, classes: Classes<'_>, forward: bool) -> Pos {
        if self.at_line_end(pos) {
            return pos;
        }
        let class = self.class_at(pos, classes);
        let mut edge = pos;
        while let Some(next) = self.step(edge, forward) {
            if self.at_line_end(next) || self.class_at(next, classes) != class {
                break;
            }
            edge = next;
        }
        edge
    }

    /// The first place from `pos`, going `forward` or back, that is not
    /// blank, or the copy's end if there is none.
    fn skip_blanks(&self, pos: Pos, classes: Classes<'_>, forward: bool) -> Pos {
        let mut at = pos;
        while self.class_at(at, classes) == Class::Blank {
            match self.step(at, forward) {
                Some(next) => at = next,
                None => break,
            }
        }
        at
    }
}

#[cfg(test)]
mod tests {
    use flummux_config::ModeKeys;

    use super::Classes;
    use crate::copy::tests::{copy_of, ctx, vi_at_top};
    use crate::copy::{Ctx, Motion, Pos};

    /// The columns `motion` stops at, `n` times from `col` of line 0.
    fn stops(text: &[u8], col: u16, motion: Motion, keys: ModeKeys, n: usize) -> Vec<u16> {
        let mut c = copy_of(20, 3, 0, text);
        let step = ctx(3, keys);
        c.motion(Motion::HistoryTop, &step);
        c.move_to(Pos { line: 0, col }, &step);
        (0..n)
            .map(|_| {
                c.motion(motion, &step);
                c.cursor().col
            })
            .collect()
    }

    #[test]
    fn next_word_stops_at_word_and_separator_runs_and_crosses_lines() {
        let (mut c, vi) = vi_at_top(20, b"foo.bar  baz\r\nqux");
        let stops: Vec<u16> = (0..3)
            .map(|_| {
                c.motion(Motion::NextWord, &vi);
                c.cursor().col
            })
            .collect();
        assert_eq!(stops, [3, 4, 9]);
        c.motion(Motion::NextWord, &vi);
        assert_eq!(c.cursor(), Pos { line: 1, col: 0 });
    }

    #[test]
    fn next_word_end_is_on_the_last_char_in_vi_and_past_it_in_emacs() {
        for (keys, col) in [(ModeKeys::Vi, 4), (ModeKeys::Emacs, 5)] {
            let mut c = copy_of(20, 3, 0, b"alpha beta");
            c.motion(Motion::HistoryTop, &ctx(3, keys));
            c.motion(Motion::NextWordEnd, &ctx(3, keys));
            assert_eq!(c.cursor().col, col, "{keys:?}");
        }
    }

    #[test]
    fn emacs_next_word_end_from_a_words_last_character_stops_past_it() {
        assert_eq!(
            stops(b"a b", 0, Motion::NextWordEnd, ModeKeys::Emacs, 2),
            [1, 3]
        );
        assert_eq!(stops(b"a bc", 0, Motion::NextWordEnd, ModeKeys::Vi, 1), [3]);
    }

    #[test]
    fn previous_word_goes_to_the_start_of_the_run() {
        let got = stops(b"foo.bar  baz", 9, Motion::PreviousWord, ModeKeys::Vi, 3);
        assert_eq!(got, [4, 3, 0]);
    }

    #[test]
    fn previous_word_crosses_back_to_the_line_above() {
        let (mut c, vi) = vi_at_top(20, b"one two\r\nthree");
        c.move_to(Pos { line: 1, col: 0 }, &vi);
        c.motion(Motion::PreviousWord, &vi);
        assert_eq!(c.cursor(), Pos { line: 0, col: 4 });
    }

    #[test]
    fn a_word_wrapped_onto_the_next_row_is_one_word() {
        let (mut c, vi) = vi_at_top(4, b"ab abcdef gh");
        c.motion(Motion::NextWord, &vi);
        c.motion(Motion::NextWord, &vi);
        assert_eq!(c.cursor(), Pos { line: 2, col: 2 });
        c.motion(Motion::PreviousWord, &vi);
        assert_eq!(c.cursor(), Pos { line: 0, col: 3 });
    }

    #[test]
    fn space_motions_treat_separators_as_word_cells() {
        let text = b"foo.bar  baz";
        assert_eq!(stops(text, 0, Motion::NextSpace, ModeKeys::Vi, 1), [9]);
        assert_eq!(stops(text, 0, Motion::NextSpaceEnd, ModeKeys::Vi, 1), [6]);
        assert_eq!(stops(text, 9, Motion::PreviousSpace, ModeKeys::Vi, 1), [0]);
    }

    #[test]
    fn word_separators_option_changes_the_classes() {
        let mut c = copy_of(20, 3, 0, b"foo.bar baz");
        let none = Ctx {
            separators: "",
            ..ctx(3, ModeKeys::Vi)
        };
        c.motion(Motion::HistoryTop, &none);
        c.motion(Motion::NextWord, &none);
        assert_eq!(c.cursor().col, 8);
    }

    #[test]
    fn the_run_under_a_place_stops_at_line_ends_but_not_at_wrapped_rows() {
        let c = copy_of(4, 3, 10, b"ab abcdef\r\nxy");
        let words = Classes::Words(crate::copy::tests::SEPARATORS);
        assert_eq!(
            c.run_at(Pos { line: 1, col: 1 }, words),
            (Pos { line: 0, col: 3 }, Pos { line: 2, col: 0 })
        );
        assert_eq!(
            c.run_at(Pos { line: 2, col: 2 }, words),
            (Pos { line: 2, col: 1 }, Pos { line: 2, col: 3 })
        );
    }

    #[test]
    fn word_motions_at_the_copy_ends_stay_in_bounds() {
        let forward = stops(b"end", 0, Motion::NextWord, ModeKeys::Vi, 4);
        assert!(forward.iter().all(|&col| col < 20), "{forward:?}");
        assert_eq!(stops(b"end", 0, Motion::PreviousWord, ModeKeys::Vi, 1), [0]);
    }

    #[test]
    fn select_word_at_a_line_end_selects_nothing_of_the_next_line() {
        let mut c = copy_of(4, 3, 10, b"abcd\r\n  xy");
        let emacs = ctx(3, ModeKeys::Emacs);
        c.motion(Motion::HistoryTop, &emacs);
        c.motion(Motion::EndOfLine, &emacs);
        assert_eq!(c.cursor(), Pos { line: 0, col: 4 });
        let words = Classes::Words(crate::copy::tests::SEPARATORS);
        assert_eq!(c.run_at(c.cursor(), words), (c.cursor(), c.cursor()));
        c.select_word(&emacs);
        assert_eq!(c.cursor(), Pos { line: 0, col: 4 });
        assert_eq!(c.selection_text(ModeKeys::Emacs, usize::MAX), "");
    }

    #[test]
    fn vi_word_ends_go_on_past_a_lines_last_word() {
        let vi = ctx(3, ModeKeys::Vi);
        for motion in [Motion::NextWordEnd, Motion::NextSpaceEnd] {
            let mut c = copy_of(10, 3, 0, b"ab cd\r\nef");
            c.move_to(Pos { line: 0, col: 4 }, &vi);
            c.motion(motion, &vi);
            assert_eq!(c.cursor(), Pos { line: 1, col: 1 }, "{motion:?}");
        }
    }

    #[test]
    fn vi_next_word_end_moves_off_a_wide_character() {
        let e = Motion::NextWordEnd;
        assert_eq!(stops("中 cat".as_bytes(), 0, e, ModeKeys::Vi, 1), [5]);
        assert_eq!(stops("中中 x".as_bytes(), 0, e, ModeKeys::Vi, 1), [2]);
        assert_eq!(stops("a 中中".as_bytes(), 0, e, ModeKeys::Vi, 1), [4]);
        assert_eq!(stops("中 cat".as_bytes(), 0, e, ModeKeys::Emacs, 1), [2]);
    }
}
