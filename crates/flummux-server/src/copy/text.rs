//! The text copy mode copies: of the selection, of the search match at the
//! cursor, of a logical line, and from the cursor to the end of its logical
//! line.

use flummux_config::ModeKeys;
use flummux_protocol::{Cell, CellWidth};

use super::select::{Shape, Span};
use super::{CopyLimits, CopyMode, Pos};

/// Text being built, which stops growing once it is longer than its limit.
struct Text {
    out: String,
    limit: usize,
}

impl Text {
    fn new(limit: usize) -> Text {
        Text {
            out: String::new(),
            limit,
        }
    }

    /// Whether the text is longer than its limit.
    fn full(&self) -> bool {
        self.out.len() > self.limit
    }

    fn push(&mut self, ch: char) {
        if !self.full() {
            self.out.push(ch);
        }
    }

    /// Appends the cells from column `from` up to `to`: a wide character
    /// once, with its marks, and a control character as a space.
    /// Returns whether the limit left out a cell that is more than a space.
    fn push_cells(&mut self, cells: &[Cell], from: u16, to: u16) -> bool {
        let to = usize::from(to).min(cells.len());
        let from = usize::from(from).min(to);
        for (i, cell) in cells[from..to].iter().enumerate() {
            if self.full() {
                return !cells[from + i..to].iter().all(shows_as_space);
            }
            self.out.extend(cell_chars(cell));
        }
        false
    }

    /// Drops the spaces that end the text after byte `from`.
    fn trim_from(&mut self, from: usize) {
        let kept = self.out[from..].trim_end_matches(' ').len();
        self.out.truncate(from + kept);
    }
}

/// The characters `cell` adds to a copy: nothing for the right half of a
/// wide character, a space for a control character, else the character and
/// its marks.
pub(super) fn cell_chars(cell: &Cell) -> impl Iterator<Item = char> + '_ {
    let (first, marks): (Option<char>, &[char]) = if cell.width == CellWidth::WideSpacer {
        (None, &[])
    } else if cell.ch.is_control() {
        (Some(' '), &[])
    } else {
        (Some(cell.ch), cell.zerowidth.as_slice())
    };
    first.into_iter().chain(marks.iter().copied())
}

/// Whether `cell` adds nothing to a copy but a space, or nothing at all.
fn shows_as_space(cell: &Cell) -> bool {
    cell.width == CellWidth::WideSpacer
        || ((cell.ch == ' ' || cell.ch.is_control()) && cell.zerowidth.is_empty())
}

impl CopyMode {
    /// The selected text under `keys`, built only until it is longer than
    /// `limit` bytes; empty with no selection. As in tmux, under vi keys a
    /// selection by character that ends past its line's text ends with a
    /// newline, unless that newline is all there is.
    pub(crate) fn selection_text(&self, keys: ModeKeys, limit: usize) -> String {
        let (Some(selection), Some(span)) = (self.selection, self.span(keys)) else {
            return String::new();
        };
        let mut text = Text::new(limit);
        if selection.lines {
            self.push_lines(&mut text, span.start.line, span.end.line);
            if keys == ModeKeys::Vi {
                text.push('\n');
            }
            return text.out;
        }
        match span.shape {
            Shape::Chars => {
                let end = Pos {
                    line: span.end.line,
                    col: span.end_col(),
                };
                self.push_range(&mut text, span.start, end);
                let past_text = !self.lines.wraps(span.end.line)
                    && span.end.col >= self.text_len(span.end.line);
                if keys == ModeKeys::Vi && past_text && !text.out.is_empty() {
                    text.push('\n');
                }
            }
            Shape::Rect => {
                self.push_rect(&mut text, &span);
            }
        }
        text.out
    }

    /// The text of the search match a copy takes on a view of `rows` rows,
    /// also the part of it off the view, built only until it is longer than
    /// `limits` allow; empty with no match that the asker may copy.
    pub(super) fn match_text(&self, rows: u16, limits: CopyLimits) -> String {
        let mut text = Text::new(limits.bytes);
        if let Some((start, end)) = self.match_to_copy(rows, limits.agent) {
            self.push_range(&mut text, start, end);
        }
        text.out
    }

    /// From the cursor to the end of its logical line, with no newline,
    /// built only until it is longer than `limit` bytes. A wide character
    /// the cursor is on is included, whichever half that is.
    pub(crate) fn end_of_line_text(&self, limit: usize) -> String {
        let mut text = Text::new(limit);
        let end = Pos {
            line: self.logical(self.cursor.line).end - 1,
            col: u16::MAX,
        };
        let start = Pos {
            col: self.off_spacer(self.cursor.line, self.cursor.col),
            ..self.cursor
        };
        self.push_range(&mut text, start, end);
        text.out
    }

    /// The logical line `line` is on, built only until it is longer than
    /// `limit` bytes. As in tmux, it ends with a newline only where a vi
    /// selection to the line's end reaches past the text of its last row:
    /// under vi keys, when that row is blank or the rectangle setting is on.
    pub(crate) fn line_text(&self, line: usize, keys: ModeKeys, limit: usize) -> String {
        let mut text = Text::new(limit);
        self.push_lines(&mut text, line, line);
        let last_row = self.logical(line).end - 1;
        if keys == ModeKeys::Vi && (self.rect || self.text_len(last_row) == 0) {
            text.push('\n');
        }
        text.out
    }

    /// The whole logical lines from `first`'s to `last`'s, joined by
    /// newlines, with none at the end.
    fn push_lines(&self, text: &mut Text, first: usize, last: usize) {
        let start = Pos {
            line: self.logical(first).start,
            col: 0,
        };
        let end = Pos {
            line: self.logical(last).end - 1,
            col: u16::MAX,
        };
        self.push_range(text, start, end);
    }

    /// The column the text of `line` ends at: its last cell for a row that
    /// wraps, else the end of its text.
    pub(super) fn row_end(&self, line: usize) -> u16 {
        if self.lines.wraps(line) {
            self.row_len(line)
        } else {
            self.text_len(line)
        }
    }

    /// The text from `from` up to `to`'s column, in reading order. Rows
    /// joined by wrapping are joined with nothing and lines with a newline.
    /// A row that wraps counts in full; any other stops at its text's end.
    /// No line is read once the text is over its limit. Returns the first
    /// line it did not read.
    fn push_range(&self, text: &mut Text, from: Pos, to: Pos) -> usize {
        let last = to.line.min(self.last_line());
        for line in from.line..=last {
            if text.full() {
                return line;
            }
            let wraps = self.lines.wraps(line);
            let cells = self.lines.cells(line);
            let len = self.row_end(line);
            let start = if line == from.line { from.col } else { 0 };
            let end = if line == to.line {
                to.col.min(len)
            } else {
                len
            };
            text.push_cells(cells, start, end);
            if line < to.line && !wraps {
                text.push('\n');
            }
        }
        last + 1
    }

    /// The rows of the rectangle `span`, each cut to its columns and, unless
    /// the limit cut it, trimmed of the spaces that end it. No row is read
    /// once the text is over its limit after the previous row's trim.
    /// Returns the first line it did not read.
    fn push_rect(&self, text: &mut Text, span: &Span) -> usize {
        for line in span.start.line..=span.end.line {
            if text.full() {
                return line;
            }
            if line > span.start.line {
                text.push('\n');
            }
            let at = text.out.len();
            let cut = text.push_cells(self.lines.cells(line), span.start.col, span.end_col());
            if !cut {
                text.trim_from(at);
            }
        }
        span.end.line + 1
    }
}

#[cfg(test)]
mod tests {
    use flummux_config::ModeKeys;

    use super::Text;
    use crate::buffers::MAX_BUFFER_BYTES as MAX;
    use crate::copy::tests::{copy_of, ctx, rect_of, vi_at_top};
    use crate::copy::{CopyMode, Motion, Pos};

    #[test]
    fn vi_includes_the_cursor_cell_and_emacs_does_not() {
        for (keys, want) in [(ModeKeys::Vi, "alpha b"), (ModeKeys::Emacs, "alpha ")] {
            let mut c = copy_of(20, 3, 0, b"alpha beta gamma");
            let k = ctx(3, keys);
            c.motion(Motion::HistoryTop, &k);
            c.begin_selection();
            for _ in 0..6 {
                c.motion(Motion::CursorRight, &k);
            }
            assert_eq!(c.selection_text(keys, MAX), want, "{keys:?}");
        }
    }

    #[test]
    fn a_selection_made_backwards_gives_the_same_text() {
        let mut c = copy_of(20, 3, 0, b"alpha beta");
        let vi = ctx(3, ModeKeys::Vi);
        c.move_to(Pos { line: 0, col: 4 }, &vi);
        c.begin_selection();
        c.move_to(Pos { line: 0, col: 0 }, &vi);
        assert_eq!(c.selection_text(ModeKeys::Vi, MAX), "alpha");
    }

    #[test]
    fn wrapped_rows_join_without_a_newline() {
        let (mut c, vi) = vi_at_top(10, b"aaaaaaaaaabbbbbbbbbbcc");
        c.begin_selection();
        c.motion(Motion::CursorDown, &vi);
        c.motion(Motion::CursorDown, &vi);
        assert_eq!(c.selection_text(ModeKeys::Vi, MAX), "aaaaaaaaaabbbbbbbbbbc");
    }

    #[test]
    fn a_line_selection_ends_with_a_newline_under_vi_keys_alone() {
        let (mut c, vi) = vi_at_top(10, b"aaaaaaaaaabbbbbbbbbbcc");
        c.motion(Motion::CursorDown, &vi);
        c.select_line();
        let line = "aaaaaaaaaabbbbbbbbbbcc";
        assert_eq!(c.selection_text(ModeKeys::Vi, MAX), format!("{line}\n"));
        assert_eq!(c.selection_text(ModeKeys::Emacs, MAX), line);
    }

    #[test]
    fn a_line_selection_drops_only_its_last_newline_under_emacs_keys() {
        let mut c = copy_of(20, 3, 0, b"one\r\n\r\ntwo");
        let emacs = ctx(3, ModeKeys::Emacs);
        c.motion(Motion::HistoryTop, &emacs);
        c.select_line();
        c.motion(Motion::CursorDown, &emacs);
        assert_eq!(c.selection_text(ModeKeys::Emacs, MAX), "one\n");
        c.motion(Motion::CursorDown, &emacs);
        assert_eq!(c.selection_text(ModeKeys::Emacs, MAX), "one\n\ntwo");
    }

    #[test]
    fn a_blank_line_selected_is_a_newline_under_vi_keys_and_nothing_under_emacs() {
        let (mut c, _) = vi_at_top(20, b"\r\nx");
        c.select_line();
        assert_eq!(c.selection_text(ModeKeys::Vi, MAX), "\n");
        assert_eq!(c.selection_text(ModeKeys::Emacs, MAX), "");
    }

    #[test]
    fn a_line_as_long_as_the_limit_fits_once_its_newline_is_dropped() {
        let (mut c, _) = vi_at_top(20, b"abcde");
        c.select_line();
        assert_eq!(c.selection_text(ModeKeys::Emacs, 5).len(), 5);
        assert_eq!(c.selection_text(ModeKeys::Vi, 5).len(), 6);
    }

    #[test]
    fn line_selection_takes_every_line_between_and_wins_over_the_rectangle() {
        let (mut c, vi) = vi_at_top(20, b"one\r\ntwo\r\nthree");
        c.motion(Motion::CursorRight, &vi);
        c.select_line();
        c.set_rect(true);
        c.motion(Motion::CursorDown, &vi);
        c.motion(Motion::CursorDown, &vi);
        assert_eq!(c.selection_text(ModeKeys::Vi, MAX), "one\ntwo\nthree\n");
    }

    #[test]
    fn rectangle_takes_columns_on_every_row() {
        let (mut c, vi) = vi_at_top(20, b"alpha\r\nomega\r\nlinen");
        for _ in 0..2 {
            c.motion(Motion::CursorRight, &vi);
        }
        c.begin_selection();
        c.set_rect(true);
        for _ in 0..2 {
            c.motion(Motion::CursorDown, &vi);
        }
        c.motion(Motion::CursorRight, &vi);
        assert_eq!(c.selection_text(ModeKeys::Vi, MAX), "ph\neg\nne");
        assert_eq!(c.selection_text(ModeKeys::Emacs, MAX), "p\ne\nn");
    }

    #[test]
    fn a_rectangle_trims_each_row() {
        let (mut c, vi) = vi_at_top(20, b"ab  cd\r\nx\r\nab  cd");
        c.begin_selection();
        c.set_rect(true);
        c.move_to(Pos { line: 2, col: 3 }, &vi);
        assert_eq!(c.selection_text(ModeKeys::Vi, MAX), "ab\nx\nab");
    }

    #[test]
    fn a_rectangle_leaves_out_only_a_cursor_column_right_of_the_anchor() {
        let cases = [
            ((0, 5), (1, 2), "cdef\ncdef", "cdef\ncdef"),
            ((1, 5), (0, 2), "cdef\ncdef", "cdef\ncdef"),
            ((0, 5), (0, 2), "cdef", "cdef"),
            ((0, 2), (1, 2), "c\nc", "c\nc"),
            ((1, 2), (0, 2), "c\nc", "c\nc"),
            ((0, 2), (0, 2), "c", "c"),
            ((0, 2), (1, 5), "cde\ncde", "cdef\ncdef"),
            ((1, 2), (0, 5), "cde\ncde", "cdef\ncdef"),
        ];
        for (anchor, cursor, emacs, vi) in cases {
            for (keys, want) in [(ModeKeys::Emacs, emacs), (ModeKeys::Vi, vi)] {
                let c = rect_of(20, b"abcdefgh\r\nabcdefgh", keys, anchor, cursor);
                assert_eq!(
                    c.selection_text(keys, MAX),
                    want,
                    "{keys:?} {anchor:?} {cursor:?}"
                );
            }
        }
    }

    #[test]
    fn other_end_changes_the_side_a_rectangle_is_cut_on() {
        for (anchor, cursor, before, after) in [
            ((0, 2), (1, 5), "cde\ncde", "cdef\ncdef"),
            ((0, 5), (1, 2), "cdef\ncdef", "cde\ncde"),
        ] {
            let mut c = rect_of(20, b"abcdefgh\r\nabcdefgh", ModeKeys::Emacs, anchor, cursor);
            assert_eq!(c.selection_text(ModeKeys::Emacs, MAX), before);
            c.other_end(&ctx(3, ModeKeys::Emacs));
            assert_eq!(c.selection_text(ModeKeys::Emacs, MAX), after);
        }
    }

    #[test]
    fn a_rectangle_made_leftward_from_past_the_text_ends_at_the_text() {
        for cols in [20, 8] {
            let c = rect_of(
                cols,
                b"abcdefgh\r\nabcdefgh",
                ModeKeys::Emacs,
                (0, 8),
                (1, 2),
            );
            assert_eq!(
                c.selection_text(ModeKeys::Emacs, MAX),
                "cdefgh\ncdefgh",
                "{cols}"
            );
        }
    }

    #[test]
    fn a_rectangle_made_leftward_from_a_wide_character_keeps_it_whole() {
        let c = rect_of(
            20,
            "a漢c\r\nabcd".as_bytes(),
            ModeKeys::Emacs,
            (0, 1),
            (1, 0),
        );
        assert_eq!(c.selection_text(ModeKeys::Emacs, MAX), "a漢\nab");
    }

    #[test]
    fn blanks_past_the_text_are_dropped_and_inner_spaces_kept() {
        let (mut c, vi) = vi_at_top(20, b"ab   \r\ncd");
        c.begin_selection();
        c.move_to(Pos { line: 1, col: 1 }, &vi);
        assert_eq!(c.selection_text(ModeKeys::Vi, MAX), "ab\ncd");

        let mut c = copy_of(20, 3, 0, b"alpha beta");
        let emacs = ctx(3, ModeKeys::Emacs);
        c.motion(Motion::HistoryTop, &emacs);
        c.begin_selection();
        c.move_to(Pos { line: 0, col: 6 }, &emacs);
        assert_eq!(c.selection_text(ModeKeys::Emacs, MAX), "alpha ");
    }

    #[test]
    fn control_cells_become_spaces() {
        let (mut c, vi) = vi_at_top(20, b"a\tb");
        c.begin_selection();
        c.move_to(Pos { line: 0, col: 8 }, &vi);
        assert_eq!(c.selection_text(ModeKeys::Vi, MAX), "a       b");
    }

    #[test]
    fn a_wide_character_wrapped_by_padding_is_copied_once() {
        let (mut c, vi) = vi_at_top(4, "abc漢x".as_bytes());
        c.begin_selection();
        c.move_to(Pos { line: 1, col: 2 }, &vi);
        assert_eq!(c.selection_text(ModeKeys::Vi, MAX), "abc漢x");
    }

    #[test]
    fn combining_marks_are_kept() {
        let (mut c, _) = vi_at_top(20, "e\u{301}".as_bytes());
        c.begin_selection();
        assert_eq!(c.selection_text(ModeKeys::Vi, MAX), "e\u{301}");
    }

    #[test]
    fn text_stops_after_the_limit() {
        let c = thirty_selected(false);
        let text = c.selection_text(ModeKeys::Vi, 50);
        assert!(text.len() > 50 && text.len() <= 51, "{}", text.len());
        assert!(c.line_text(0, ModeKeys::Vi, 3).len() <= 4);
    }

    #[test]
    fn a_rectangle_cut_by_the_limit_stays_over_it() {
        let (mut c, vi) = vi_at_top(20, b"abcde fg\r\nabcde   x");
        c.begin_selection();
        c.set_rect(true);
        c.move_to(Pos { line: 0, col: 6 }, &vi);
        assert_eq!(c.selection_text(ModeKeys::Vi, 5), "abcde ");
        c.move_to(Pos { line: 1, col: 0 }, &vi);
        c.begin_selection();
        c.move_to(Pos { line: 1, col: 6 }, &vi);
        assert_eq!(c.selection_text(ModeKeys::Vi, 5), "abcde");
    }

    #[test]
    fn copying_a_blank_copy_gives_nothing() {
        let mut c = copy_of(5, 2, 10, b"");
        assert_eq!(c.selection_text(ModeKeys::Vi, MAX), "");
        c.begin_selection();
        assert_eq!(c.selection_text(ModeKeys::Vi, MAX), "");
        assert_eq!(c.selection_text(ModeKeys::Emacs, MAX), "");
        assert_eq!(c.end_of_line_text(MAX), "");
    }

    #[test]
    fn end_of_line_and_line_texts_take_the_logical_line() {
        let mut c = copy_of(10, 3, 10, b"aaaaaaaaaabbbbbbbbbbcc\r\nnext");
        let vi = ctx(3, ModeKeys::Vi);
        c.motion(Motion::HistoryTop, &vi);
        c.move_to(Pos { line: 0, col: 8 }, &vi);
        assert_eq!(c.end_of_line_text(MAX), "aabbbbbbbbbbcc");
        for keys in [ModeKeys::Vi, ModeKeys::Emacs] {
            assert_eq!(c.line_text(1, keys, MAX), "aaaaaaaaaabbbbbbbbbbcc");
        }
    }

    #[test]
    fn a_space_carrying_a_mark_ends_a_line_and_is_copied() {
        let c = copy_of(20, 3, 0, "a \u{301}".as_bytes());
        assert_eq!(c.line_text(0, ModeKeys::Emacs, MAX), "a \u{301}");
        let plain = copy_of(20, 3, 0, b"a   ");
        assert_eq!(plain.line_text(0, ModeKeys::Emacs, MAX), "a");
    }

    #[test]
    fn a_line_copied_under_vi_keys_keeps_its_newline_past_its_text() {
        let mut c = copy_of(4, 4, 0, b"\r\nab\r\nabcd ");
        let cases = [
            (0, "\n", ""),
            (1, "ab", "ab"),
            (2, "abcd\n", "abcd"),
            (3, "abcd\n", "abcd"),
        ];
        for (line, vi, emacs) in cases {
            assert_eq!(c.line_text(line, ModeKeys::Vi, MAX), vi, "line {line}");
            assert_eq!(
                c.line_text(line, ModeKeys::Emacs, MAX),
                emacs,
                "line {line}"
            );
        }
        c.set_rect(true);
        assert_eq!(c.line_text(1, ModeKeys::Vi, MAX), "ab\n");
        assert_eq!(c.line_text(1, ModeKeys::Emacs, MAX), "ab");
    }

    /// A copy of 30 lines of `123456789` with a selection from the top-left
    /// corner to the last line's column 8, a rectangle if `rect`.
    fn thirty_selected(rect: bool) -> CopyMode {
        let mut output = "123456789\r\n".repeat(29);
        output.push_str("123456789");
        let mut c = copy_of(20, 3, 100, output.as_bytes());
        let vi = ctx(3, ModeKeys::Vi);
        c.motion(Motion::HistoryTop, &vi);
        c.begin_selection();
        c.set_rect(rect);
        c.move_to(Pos { line: 29, col: 8 }, &vi);
        c
    }

    #[test]
    fn a_copy_past_its_limit_reads_no_further_line() {
        let c = thirty_selected(false);
        let end = Pos {
            line: 29,
            col: u16::MAX,
        };
        assert_eq!(
            c.push_range(&mut Text::new(5), Pos { line: 0, col: 0 }, end),
            1
        );
        let c = thirty_selected(true);
        let span = c.span(ModeKeys::Vi).expect("a rectangle is selected");
        assert_eq!(c.push_rect(&mut Text::new(5), &span), 1);
    }
}
