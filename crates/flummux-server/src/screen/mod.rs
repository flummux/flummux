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
use flummux_protocol::{Cell, CellWidth, Cursor, Size, TermModes};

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
    // The server tracks a session's size itself; only tests read it back to
    // check the screen and the session agree.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "only tests read a screen's size back")
    )]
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

/// Narrowest grid handed to the emulator. `alacritty_terminal` indexes out of
/// bounds when a double-width character is printed into a one-column grid,
/// so a hostile program in a one-column pane could otherwise crash the
/// server. Snapshots are cropped back to the requested size.
const MIN_EMULATOR_COLS: usize = 2;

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
        usize::from(self.0.cols).max(MIN_EMULATOR_COLS)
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
                let mut cell = convert::cell(&grid[point]);
                // The emulator grid can be wider than the requested size (see
                // MIN_EMULATOR_COLS). A double-width cell in the last visible
                // column would lose its spacer to the crop, and the protocol
                // requires every `Wide` to be followed by a `WideSpacer`.
                if cell.width == CellWidth::Wide && col + 1 == self.size.cols {
                    cell = Cell::blank();
                }
                cells.push(cell);
            }
        }
        let mode = *self.term.mode();
        // CPR/DSR replies come straight from the emulator, so in a one-column
        // pane the reported column can be 2 even though the cursor is clamped.
        let cursor = grid.cursor.point;
        Snapshot {
            size: self.size,
            cells,
            cursor: Cursor {
                row: u16::try_from(cursor.line.0).unwrap_or(0),
                col: u16::try_from(cursor.column.0)
                    .unwrap_or(0)
                    .min(self.size.cols.saturating_sub(1)),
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

    /// Protocol invariant: every `Wide` cell is followed, in its row, by a
    /// `WideSpacer`.
    fn assert_wide_cells_have_spacers(s: &Snapshot) {
        for row in 0..s.size.rows {
            for col in 0..s.size.cols {
                if cell(s, row, col).width == CellWidth::Wide {
                    assert!(col + 1 < s.size.cols, "Wide in last column, row {row}");
                    assert_eq!(cell(s, row, col + 1).width, CellWidth::WideSpacer);
                }
                if cell(s, row, col).width == CellWidth::WideSpacer {
                    assert!(col > 0 && cell(s, row, col - 1).width == CellWidth::Wide);
                }
            }
        }
    }

    #[test]
    fn wrapped_wide_char_leaves_no_orphan_spacer() {
        let snap = screen(2, 2, "a界".as_bytes()).0.snapshot();
        assert_wide_cells_have_spacers(&snap);
    }

    #[test]
    fn wide_char_in_one_column_screen_has_no_orphan_wide_cell() {
        let snap = screen(1, 2, "界".as_bytes()).0.snapshot();
        assert_eq!(snap.cells.len(), snap.size.area());
        assert_wide_cells_have_spacers(&snap);
    }

    fn first(input: &[u8]) -> Cell {
        cell(&screen(10, 3, input).0.snapshot(), 0, 0).clone()
    }

    #[test]
    fn named_and_indexed_colours_convert() {
        assert_eq!(first(b"\x1b[91mX").fg, Color::Indexed(9));
        assert_eq!(first(b"\x1b[38;5;200mX").fg, Color::Indexed(200));
        assert_eq!(first(b"\x1b[44mX").bg, Color::Indexed(4));
    }

    #[test]
    fn default_colours_stay_default_and_reset() {
        let c = first(b"X");
        assert_eq!((c.fg, c.bg), (Color::Default, Color::Default));
        let c = first(b"\x1b[1;31;44m\x1b[0mX");
        assert_eq!(
            (c.fg, c.bg, c.attrs),
            (Color::Default, Color::Default, Attrs::EMPTY)
        );
    }

    #[test]
    fn each_sgr_attribute_sets_its_own_flag() {
        for (sgr, attr) in [
            ("1", Attrs::BOLD),
            ("2", Attrs::DIM),
            ("3", Attrs::ITALIC),
            ("4", Attrs::UNDERLINE),
            ("7", Attrs::REVERSE),
            ("8", Attrs::HIDDEN),
            ("9", Attrs::STRIKE),
        ] {
            let c = first(format!("\x1b[{sgr}mX").as_bytes());
            assert_eq!(c.attrs, attr, "SGR {sgr}");
        }
    }

    #[test]
    fn hostile_input_never_panics() {
        let mut corpus: Vec<Vec<u8>> = vec![
            b"\x1b[999999999;999999999H".to_vec(),
            b"\x1b[999999999A\x1b[999999999B\x1b[999999999C\x1b[999999999D".to_vec(),
            b"\x1b[999999999L\x1b[999999999M\x1b[999999999@\x1b[999999999P".to_vec(),
            b"\x1b[999999999S\x1b[999999999T\x1b[999999999X".to_vec(),
            b"\x1b[999999999;1;1;1;1;1;1;1;1;1;1;1;1;1;1;1;1;1;1;1r".to_vec(),
            vec![0xff, 0xfe, 0xc0, 0x80, 0xe2, 0x82, b'a', 0xf0, 0x9f],
            b"\x1b]0;unterminated title".to_vec(),
            b"\x1bP1$rno terminator".to_vec(),
            "界界界a".as_bytes().to_vec(),
            b"\x1b[".to_vec(),
            b"\x1b[38;2;1".to_vec(),
            b"\x1b[?1049h\x1b[?1049l\x1b[?1049h".to_vec(),
            b"\x1b[6n\x1b[c\x1b[>c\x1b[5n".to_vec(),
        ];
        let mut state: u64 = 0x2545_F491_4F6C_DD1D;
        for _ in 0..64 {
            let chunk = (0..256)
                .map(|_| {
                    state = state
                        .wrapping_mul(6_364_136_223_846_793_005)
                        .wrapping_add(1_442_695_040_888_963_407);
                    state.to_be_bytes()[0]
                })
                .collect();
            corpus.push(chunk);
        }
        let sizes = [
            Size::new(1, 1),
            Size::new(2, 1),
            Size::new(1, 5),
            Size::new(40, 10),
            Size::new(3, 3),
        ];
        let mut s = new_screen(Size::new(10, 3));
        for (i, input) in corpus.iter().enumerate() {
            s.resize(sizes[i % sizes.len()]);
            s.feed(input);
            let snap = s.snapshot();
            assert_eq!(snap.cells.len(), snap.size.area());
            assert!(snap.cursor.row < snap.size.rows && snap.cursor.col < snap.size.cols);
            assert_wide_cells_have_spacers(&snap);
        }
    }
}
