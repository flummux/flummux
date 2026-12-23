//! A frozen copy of a terminal's lines, for reading while output goes on.

use std::sync::Arc;

use flummux_protocol::Cell;

use crate::grid::{End, Row};

/// A frozen copy of a terminal's lines: the history (primary screen only)
/// followed by the screen. It shares rows with the terminal, which copies a
/// row before writing to one that is shared, so later output, eviction from
/// history and clears leave the copy as it was.
#[derive(Debug, Clone)]
pub struct Scrollback {
    rows: Vec<Arc<Row>>,
    history: usize,
    cols: u16,
    cursor: (usize, u16),
}

impl Scrollback {
    /// A copy of `history` lines followed by the `screen` rows, `cols` wide,
    /// with the cursor at `cursor` (row, column) on the screen.
    pub(crate) fn new(
        history: impl IntoIterator<Item = Arc<Row>>,
        screen: impl IntoIterator<Item = Arc<Row>>,
        cols: u16,
        cursor: (u16, u16),
    ) -> Scrollback {
        let mut rows: Vec<Arc<Row>> = history.into_iter().collect();
        let history = rows.len();
        rows.extend(screen);
        Scrollback {
            rows,
            history,
            cols,
            cursor: (history + usize::from(cursor.0), cursor.1),
        }
    }

    /// Lines in the copy: history and screen.
    #[must_use]
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Whether the copy has no lines.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Lines of history at the front of the copy.
    #[must_use]
    pub fn history(&self) -> usize {
        self.history
    }

    /// The width of the screen when the copy was taken.
    #[must_use]
    pub fn cols(&self) -> u16 {
        self.cols
    }

    /// The cells of line `line`, none past the end. A last cell that is
    /// padding before a wide character on the next line is left out, and a
    /// line of history may stop before the width: the cells it leaves out
    /// are default blanks. In a copy of a one-column screen a wide character
    /// is a `Wide` cell with no spacer after it (X2).
    #[must_use]
    pub fn cells(&self, line: usize) -> &[Cell] {
        let Some(row) = self.rows.get(line) else {
            return &[];
        };
        let cells = row.cells.as_slice();
        match cells.len().checked_sub(1) {
            Some(last) if row.pads_last() => &cells[..last],
            _ => cells,
        }
    }

    /// Whether line `line` continues on the next: printing wrapped from its
    /// last column. False past the end. A line of history may stop before
    /// the width, so its last cell is not always that column.
    #[must_use]
    pub fn wraps(&self, line: usize) -> bool {
        let last = self.cols.saturating_sub(1);
        self.rows
            .get(line)
            .is_some_and(|row| row.has(last, End::Wrap))
    }

    /// The terminal's cursor when the copy was taken, as (line, column).
    #[must_use]
    pub fn cursor(&self) -> (usize, u16) {
        self.cursor
    }
}

#[cfg(test)]
mod tests {
    use crate::{Config, Size, Terminal};

    use super::Scrollback;

    fn term(cols: u16, rows: u16, history: usize) -> Terminal {
        Terminal::new(Size::new(cols, rows), Config { history })
    }

    fn text(s: &Scrollback, line: usize) -> String {
        let line: String = s
            .cells(line)
            .iter()
            .filter(|c| c.width != flummux_protocol::CellWidth::WideSpacer)
            .map(|c| c.ch)
            .collect();
        line.trim_end_matches(' ').to_owned()
    }

    #[test]
    fn holds_history_then_screen() {
        let mut t = term(10, 3, 100);
        t.feed(b"a\r\nb\r\nc\r\nd\r\ne");
        let s = t.scrollback();
        assert_eq!((s.len(), s.history(), s.cols()), (5, 2, 10));
        assert_eq!(text(&s, 0), "a");
        assert_eq!(text(&s, 4), "e");
        assert_eq!(s.cursor(), (4, 1));
        assert_eq!(s.cells(5), &[]);
    }

    #[test]
    fn marks_wrapped_rows_and_drops_padding() {
        let mut t = term(4, 3, 100);
        t.feed("abcdef\r\nabc漢x".as_bytes());
        let s = t.scrollback();
        assert!(s.wraps(0));
        assert!(!s.wraps(1));
        assert!(s.wraps(2));
        assert_eq!(s.cells(2).len(), 3);
    }

    #[test]
    fn a_wrap_moved_off_the_last_column_does_not_join_lines_in_history() {
        let mut t = term(10, 3, 100);
        t.feed(b"abcdefghijkl\x1b[1;1H\x1b[5P\x1b[3;1H\r\n\r\n\r\n");
        let s = t.scrollback();
        assert_eq!((text(&s, 0), text(&s, 1)), ("fghij".into(), "kl".into()));
        assert!(!s.wraps(0));

        let mut t = term(10, 3, 100);
        t.feed(b"abcdefghijkl\r\n\r\n\r\n");
        let s = t.scrollback();
        assert!(s.wraps(0));
        assert!(!s.wraps(1));
    }

    /// X36, as copy mode sees it.
    #[test]
    fn x36_a_clear_ends_the_wrap_but_not_in_a_copy_taken_before() {
        let mut t = term(4, 2, 100);
        t.feed(b"abcdef\r\ng");
        let before = t.scrollback();
        t.feed(b"\x1b[1;1H\x1b[2K");
        assert!(before.wraps(0));
        assert!(!t.scrollback().wraps(0));
    }

    #[test]
    fn later_output_eviction_and_clears_do_not_change_it() {
        let mut t = term(10, 2, 3);
        t.feed(b"one\r\ntwo\r\nthree");
        let s = t.scrollback();
        let before: Vec<String> = (0..s.len()).map(|l| text(&s, l)).collect();
        t.feed(b"\r\n4\r\n5\r\n6\r\n7\r\n8\x1b[2J\x1b[3J\x1bc");
        let after: Vec<String> = (0..s.len()).map(|l| text(&s, l)).collect();
        assert_eq!(before, after);
    }

    #[test]
    fn alternate_screen_has_no_history() {
        let mut t = term(10, 2, 100);
        t.feed(b"a\r\nb\r\nc\x1b[?1049h\x1b[Hz");
        let s = t.scrollback();
        assert_eq!((s.len(), s.history()), (2, 0));
        assert_eq!(text(&s, 0), "z");
    }
}
