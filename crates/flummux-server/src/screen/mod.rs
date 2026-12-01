//! Terminal emulation behind our own trait.
//!
//! `alacritty_terminal` is mature but its API churns between releases, so
//! nothing from it may leave this module. Callers see only protocol types.

mod convert;

use std::sync::{Arc, Mutex, PoisonError};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::Processor;
use flummux_protocol::{Cell, Cursor, Size, TermModes};

/// A copy of everything visible on a screen at one instant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Snapshot {
    /// Grid size.
    pub(crate) size: Size,
    /// Row-major cells; `len == size.area()`.
    pub(crate) cells: Vec<Cell>,
    /// Cursor state.
    pub(crate) cursor: Cursor,
    /// Input-relevant terminal modes.
    pub(crate) modes: TermModes,
}

/// A terminal emulator holding one pane's screen.
pub(crate) trait Screen: Send {
    /// Parses PTY output. Returns bytes the terminal wants written back to the
    /// PTY (cursor-position and device-attribute replies).
    fn feed(&mut self, bytes: &[u8]) -> Vec<u8>;
    /// Resizes the grid.
    fn resize(&mut self, size: Size);
    /// Current grid size.
    fn size(&self) -> Size;
    /// Copies out the visible screen.
    fn snapshot(&self) -> Snapshot;
}

/// Creates the default emulator.
pub(crate) fn new_screen(size: Size) -> Box<dyn Screen> {
    Box::new(AlacrittyScreen::new(size))
}

/// Collects replies the terminal wants sent back to the PTY. Everything else
/// the emulator reports (title, bell, colour queries) is not acted on in M1.
#[derive(Clone, Default)]
struct Replies(Arc<Mutex<Vec<u8>>>);

impl EventListener for Replies {
    fn send_event(&self, event: Event) {
        match event {
            Event::PtyWrite(text) => {
                // A poisoned lock only means another thread panicked mid-push;
                // the buffer is still a valid byte vector.
                self.0
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .extend_from_slice(text.as_bytes());
            }
            other => tracing::trace!(event = ?other, "ignoring terminal event"),
        }
    }
}

/// Grid dimensions as `alacritty_terminal` wants them.
struct Dims(Size);

impl Dimensions for Dims {
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }
    fn screen_lines(&self) -> usize {
        usize::from(self.0.rows)
    }
    fn columns(&self) -> usize {
        usize::from(self.0.cols)
    }
}

struct AlacrittyScreen {
    term: Term<Replies>,
    parser: Processor,
    replies: Replies,
    size: Size,
}

impl AlacrittyScreen {
    fn new(size: Size) -> Self {
        let replies = Replies::default();
        let term = Term::new(Config::default(), &Dims(size), replies.clone());
        AlacrittyScreen {
            term,
            parser: Processor::new(),
            replies,
            size,
        }
    }
}

impl Screen for AlacrittyScreen {
    fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.parser.advance(&mut self.term, bytes);
        std::mem::take(
            &mut *self
                .replies
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        )
    }

    fn resize(&mut self, size: Size) {
        self.term.resize(Dims(size));
        self.size = size;
    }

    fn size(&self) -> Size {
        self.size
    }

    fn snapshot(&self) -> Snapshot {
        let grid = self.term.grid();
        let mut cells = Vec::with_capacity(self.size.area());
        for row in 0..self.size.rows {
            for col in 0..self.size.cols {
                let point = Point::new(Line(i32::from(row)), Column(usize::from(col)));
                cells.push(convert::cell(&grid[point]));
            }
        }
        let mode = *self.term.mode();
        let cursor = grid.cursor.point;
        Snapshot {
            size: self.size,
            cells,
            cursor: Cursor {
                row: u16::try_from(cursor.line.0).unwrap_or(0),
                col: u16::try_from(cursor.column.0).unwrap_or(0),
                visible: mode.contains(TermMode::SHOW_CURSOR),
            },
            modes: convert::modes(mode),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flummux_protocol::{Attrs, CellWidth, Color};

    fn screen(cols: u16, rows: u16, input: &[u8]) -> (Box<dyn Screen>, Vec<u8>) {
        let mut s = new_screen(Size::new(cols, rows));
        let reply = s.feed(input);
        (s, reply)
    }

    fn cell(s: &Snapshot, row: u16, col: u16) -> &Cell {
        &s.cells[usize::from(row) * usize::from(s.size.cols) + usize::from(col)]
    }

    fn text_row(s: &Snapshot, row: u16) -> String {
        (0..s.size.cols)
            .map(|c| cell(s, row, c).ch)
            .collect::<String>()
            .trim_end()
            .to_owned()
    }

    #[test]
    fn plain_text_lands_in_grid() {
        let (s, _) = screen(10, 3, b"hello");
        let snap = s.snapshot();
        assert_eq!(text_row(&snap, 0), "hello");
        assert_eq!(
            snap.cursor,
            Cursor {
                row: 0,
                col: 5,
                visible: true
            }
        );
    }

    #[test]
    fn newline_moves_down() {
        let snap = screen(10, 3, b"a\r\nb").0.snapshot();
        assert_eq!(text_row(&snap, 0), "a");
        assert_eq!(text_row(&snap, 1), "b");
    }

    #[test]
    fn sgr_sets_colour_and_bold() {
        let snap = screen(10, 3, b"\x1b[1;31mX").0.snapshot();
        let c = cell(&snap, 0, 0);
        assert_eq!(c.fg, Color::Indexed(1));
        assert!(c.attrs.contains(Attrs::BOLD));
    }

    #[test]
    fn truecolor_is_rgb() {
        let snap = screen(10, 3, b"\x1b[38;2;1;2;3mX").0.snapshot();
        assert_eq!(cell(&snap, 0, 0).fg, Color::Rgb(1, 2, 3));
    }

    #[test]
    fn wide_char_has_spacer() {
        let snap = screen(10, 3, "界".as_bytes()).0.snapshot();
        assert_eq!(cell(&snap, 0, 0).width, CellWidth::Wide);
        assert_eq!(cell(&snap, 0, 1).width, CellWidth::WideSpacer);
    }

    #[test]
    fn combining_char_is_zerowidth() {
        let snap = screen(10, 3, "e\u{301}".as_bytes()).0.snapshot();
        let c = cell(&snap, 0, 0);
        assert_eq!(c.ch, 'e');
        assert_eq!(c.zerowidth, vec!['\u{301}']);
    }

    #[test]
    fn cursor_position_report_is_returned() {
        let (_, reply) = screen(10, 3, b"ab\x1b[6n");
        assert_eq!(reply, b"\x1b[1;3R");
    }

    #[test]
    fn modes_are_reported() {
        let (mut s, _) = screen(10, 3, b"\x1b[?1h\x1b=\x1b[?2004h");
        let on = TermModes {
            app_cursor: true,
            app_keypad: true,
            bracketed_paste: true,
        };
        assert_eq!(s.snapshot().modes, on);
        s.feed(b"\x1b[?25l");
        assert!(!s.snapshot().cursor.visible);
    }

    #[test]
    fn resize_changes_size_and_cells_len() {
        let (mut s, _) = screen(10, 3, b"");
        s.resize(Size::new(20, 5));
        let snap = s.snapshot();
        assert_eq!(s.size(), Size::new(20, 5));
        assert_eq!(snap.size, Size::new(20, 5));
        assert_eq!(snap.cells.len(), 100);
    }
}
