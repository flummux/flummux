//! The `flummux-term` emulator behind the [`Screen`] trait.

use std::ops::Range;

use flummux_protocol::{Cell, Cursor, Size, TermModes};
use flummux_term as term;

use super::{
    Fed, FrozenLines, MouseEncoding, MouseReport, OverLimit, PaneModes, Screen, Snapshot, push_row,
};

/// The most bytes of a title a pane keeps.
#[cfg(test)]
pub(crate) const MAX_TITLE_BYTES: usize = term::MAX_TITLE_BYTES;

/// A pane's screen kept by `flummux-term`.
pub(super) struct TermScreen {
    term: term::Terminal,
}

impl TermScreen {
    /// A blank screen of `size` keeping `history` lines.
    pub(super) fn new(size: Size, history: usize) -> TermScreen {
        let config = term::Config { history };
        TermScreen {
            term: term::Terminal::new(term_size(size), config),
        }
    }
}

fn term_size(size: Size) -> term::Size {
    term::Size::new(size.cols, size.rows)
}

fn size(s: term::Size) -> Size {
    Size::new(s.cols, s.rows)
}

fn cursor(c: term::Cursor) -> Cursor {
    Cursor {
        row: c.row,
        col: c.col,
        visible: c.visible,
        style: c.style,
    }
}

fn modes(m: term::Modes) -> PaneModes {
    PaneModes {
        term: TermModes {
            app_cursor: m.app_cursor,
            app_keypad: m.app_keypad,
            bracketed_paste: m.bracketed_paste,
        },
        mouse: match m.mouse {
            term::MouseMode::Off => MouseReport::Off,
            term::MouseMode::Click => MouseReport::Click,
            term::MouseMode::Drag => MouseReport::Drag,
            term::MouseMode::Motion => MouseReport::Motion,
        },
        mouse_encoding: if m.sgr_mouse {
            MouseEncoding::Sgr
        } else if m.utf8_mouse {
            MouseEncoding::Utf8
        } else {
            MouseEncoding::X10
        },
        focus_events: m.focus_events,
        alt_screen: m.alt_screen,
        alternate_scroll: m.alternate_scroll,
    }
}

impl Screen for TermScreen {
    fn renewed(&self, size: Size, history: usize) -> Box<dyn Screen> {
        let config = term::Config { history };
        Box::new(TermScreen {
            term: self.term.renewed(term_size(size), config),
        })
    }

    fn feed_within(&mut self, bytes: &[u8], budget: usize) -> Fed {
        let term::Fed { consumed, replies } = self.term.feed_within(bytes, budget);
        Fed { consumed, replies }
    }

    fn resize(&mut self, size: Size) {
        self.term.resize(term_size(size));
    }

    fn size(&self) -> Size {
        size(self.term.size())
    }

    fn snapshot(&self) -> Snapshot {
        let size = self.size();
        let mut cells = Vec::with_capacity(size.area());
        for row in 0..size.rows {
            push_row(&mut cells, self.term.view_row(row), size.cols);
        }
        Snapshot {
            size,
            cells,
            cursor: self.cursor(),
            modes: modes(self.term.modes()).term,
        }
    }

    fn cursor(&self) -> Cursor {
        cursor(self.term.cursor())
    }

    fn live_row(&self, row: u16) -> &[Cell] {
        self.term.live_row(row)
    }

    fn live_cursor(&self) -> Cursor {
        cursor(self.term.live_cursor())
    }

    fn scroll(&mut self, lines: i32) {
        self.term.scroll(lines);
    }

    fn scroll_position(&self) -> (usize, usize) {
        self.term.scroll_position()
    }

    fn reset_scroll(&mut self) {
        self.term.reset_scroll();
    }

    fn pane_modes(&self) -> PaneModes {
        modes(self.term.modes())
    }

    fn sync_open(&self) -> bool {
        self.term.sync_open()
    }

    fn release_sync(&mut self) {
        self.term.release_sync();
    }

    fn freeze(&self) -> FrozenLines {
        FrozenLines::new(self.term.scrollback())
    }

    fn title(&self) -> &str {
        self.term.title()
    }

    fn take_clipboard(&mut self) -> Option<String> {
        self.term.take_clipboard()
    }

    fn take_window_name(&mut self) -> Option<String> {
        self.term.take_window_name()
    }

    fn sync_epoch(&self) -> u64 {
        self.term.sync_epoch()
    }

    fn bells(&self) -> u64 {
        self.term.bells()
    }

    fn capture(
        &self,
        lines: Range<usize>,
        escapes: bool,
        max_bytes: usize,
    ) -> Result<Vec<String>, OverLimit> {
        let mut bytes = 0usize;
        let mut captured = Vec::new();
        for line in self.term.lines_text(lines, escapes) {
            bytes = bytes.saturating_add(line.len() + 1);
            if bytes > max_bytes {
                return Err(OverLimit);
            }
            captured.push(line);
        }
        Ok(captured)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_resize_changes_the_size_and_the_snapshot() {
        let mut s = TermScreen::new(Size::new(4, 2), 0);
        s.resize(Size::new(6, 3));
        assert_eq!(s.size(), Size::new(6, 3));
        assert_eq!(s.snapshot().cells.len(), 18);
    }

    #[test]
    fn a_scrolled_snapshot_pads_short_history_lines() {
        let mut s = TermScreen::new(Size::new(6, 2), 10);
        s.feed(b"ab\r\n\r\n");
        s.scroll(1);
        let cells = s.snapshot().cells;
        assert_eq!(cells.len(), 12);
        assert!(cells[2..6].iter().all(|c| *c == Cell::blank()));
    }

    #[test]
    fn the_live_screen_is_read_while_scrolled_back() {
        let mut s = TermScreen::new(Size::new(6, 2), 10);
        s.feed(b"a\r\nb\r\nc");
        s.scroll(1);
        assert_eq!(s.snapshot().cells[0].ch, 'a');
        assert_eq!((s.live_row(0)[0].ch, s.live_row(1)[0].ch), ('b', 'c'));
        let live = s.live_cursor();
        assert_eq!((live.row, live.col, live.visible), (1, 1, true));
        assert_eq!(s.live_row(2).len(), 0);
    }

    #[test]
    fn a_capture_stops_at_its_byte_limit() {
        let mut s = TermScreen::new(Size::new(4, 2), 0);
        s.feed(b"ab\r\ncd");
        let both = vec!["ab".to_owned(), "cd".to_owned()];
        assert_eq!(s.capture(0..2, false, 6), Ok(both));
        assert_eq!(s.capture(0..2, false, 5), Err(OverLimit));
    }

    #[test]
    fn sgr_mouse_wins_over_utf8_mouse_when_both_are_set() {
        let encoding = |sgr_mouse, utf8_mouse| {
            let m = term::Modes {
                sgr_mouse,
                utf8_mouse,
                ..term::Modes::default()
            };
            modes(m).mouse_encoding
        };
        assert_eq!(encoding(false, false), MouseEncoding::X10);
        assert_eq!(encoding(false, true), MouseEncoding::Utf8);
        assert_eq!(encoding(true, false), MouseEncoding::Sgr);
        assert_eq!(encoding(true, true), MouseEncoding::Sgr);
    }

    #[test]
    fn the_mouse_encoding_falls_back_to_utf8_when_sgr_is_reset() {
        let encoding = |bytes: &[u8]| {
            let mut s = TermScreen::new(Size::new(10, 3), 0);
            s.feed(bytes);
            s.pane_modes().mouse_encoding
        };
        assert_eq!(encoding(b"\x1b[?1005h"), MouseEncoding::Utf8);
        assert_eq!(encoding(b"\x1b[?1006h"), MouseEncoding::Sgr);
        assert_eq!(
            encoding(b"\x1b[?1006h\x1b[?1005h\x1b[?1006l"),
            MouseEncoding::Utf8
        );
        assert_eq!(
            encoding(b"\x1b[?1005h\x1b[?1006h\x1b[?1006l"),
            MouseEncoding::X10
        );
    }
}
