//! The `alacritty_terminal` emulator, kept as the oracle the differential
//! tests compare `flummux-term` against.

use std::sync::{Arc, Mutex, PoisonError};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::Processor;
use flummux_protocol::{Cell, CellWidth, Cursor, Size};

use super::{PaneModes, Screen, Snapshot, capped::Capped, convert};

/// The farthest one scroll may reach. alacritty adds the count to the display
/// offset in an `i32`, so the count is held to half its range, which still
/// covers any history there can be.
const MAX_SCROLL_REACH: i32 = i32::MAX / 2;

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

pub(super) struct AlacrittyScreen {
    term: Term<Replies>,
    parser: Processor,
    replies: Replies,
    size: Size,
    history: usize,
}

impl AlacrittyScreen {
    pub(super) fn new(size: Size, history: usize) -> Self {
        let replies = Replies::default();
        let config = Config {
            scrolling_history: history,
            ..Config::default()
        };
        let term = Term::new(config, &Dims(size), replies.clone());
        AlacrittyScreen {
            term,
            parser: Processor::new(),
            replies,
            size,
            history,
        }
    }
}

/// Reduces `bytes` to ASCII, turning each non-ASCII UTF-8 character into one
/// `?`. `alacritty_terminal` indexes out of bounds when a double-width
/// character is printed into a one-column grid, so a hostile program in a
/// one-column pane could otherwise crash the server. ASCII is always one cell
/// wide, and a stateless filter (keep the lead byte, drop the continuation
/// bytes) needs no width table and survives a character split across reads.
fn ascii_only(bytes: &[u8]) -> Vec<u8> {
    bytes
        .iter()
        .filter_map(|&b| match b {
            0..=0x7f => Some(b),
            0x80..=0xbf => None,
            0xc0..=0xff => Some(b'?'),
        })
        .collect()
}

impl AlacrittyScreen {
    /// Moves the scrolled view by the lines the last feed added to history,
    /// so it stays on the same line. The emulator moves it by the lines that
    /// scrolled instead, which is more when a region with a top margin scrolls
    /// without making history. Once history is full the emulator is left to
    /// it: it holds the view on its line until it reaches the oldest one, and
    /// a rotation of full history cannot be told from a region scrolling.
    fn anchor_view(&mut self, before: (usize, usize)) {
        let (offset, history) = before;
        let grid = self.term.grid();
        let (now_offset, now_history) = (grid.display_offset(), grid.history_size());
        if offset == 0 || now_history >= self.history || now_history < history {
            return;
        }
        let target = (offset + now_history - history).min(now_history);
        let delta = i64::try_from(target).unwrap_or(0) - i64::try_from(now_offset).unwrap_or(0);
        self.term
            .scroll_display(Scroll::Delta(i32::try_from(delta).unwrap_or(0)));
    }
}

/// Blanks any half of a wide character whose partner is missing from the row.
/// Erases and overwrites can remove one half, and the protocol requires every
/// `Wide` to be followed by its `WideSpacer`.
fn blank_unpaired_halves(row: &mut [Cell]) {
    let widths: Vec<CellWidth> = row.iter().map(|c| c.width).collect();
    for (i, cell) in row.iter_mut().enumerate() {
        let left_is_wide = i > 0 && widths[i - 1] == CellWidth::Wide;
        let right_is_spacer = widths.get(i + 1) == Some(&CellWidth::WideSpacer);
        let orphan = match widths[i] {
            CellWidth::Wide => !right_is_spacer,
            CellWidth::WideSpacer => !left_is_wide,
            CellWidth::Normal => false,
        };
        if orphan {
            *cell = Cell::blank();
        }
    }
}

impl Screen for AlacrittyScreen {
    fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        let filtered;
        let bytes = if self.size.cols == 1 {
            filtered = ascii_only(bytes);
            &filtered
        } else {
            bytes
        };
        let before = self.scroll_position();
        self.parser.advance(&mut Capped::new(&mut self.term), bytes);
        self.anchor_view(before);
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
        let (offset, _) = self.scroll_position();
        let offset = i32::try_from(offset).unwrap_or(0);
        let mut cells = Vec::with_capacity(self.size.area());
        for row in 0..self.size.rows {
            for col in 0..self.size.cols {
                let line = Line(i32::from(row) - offset);
                let point = Point::new(line, Column(usize::from(col)));
                cells.push(convert::cell(&grid[point]));
            }
            let row_start = cells.len() - usize::from(self.size.cols);
            blank_unpaired_halves(&mut cells[row_start..]);
        }
        let mode = *self.term.mode();
        let cursor = grid.cursor.point;
        Snapshot {
            size: self.size,
            cells,
            cursor: Cursor {
                row: u16::try_from(cursor.line.0).unwrap_or(0),
                col: u16::try_from(cursor.column.0)
                    .unwrap_or(0)
                    .min(self.size.cols.saturating_sub(1)),
                visible: mode.contains(TermMode::SHOW_CURSOR) && offset == 0,
            },
            modes: convert::modes(mode),
        }
    }

    fn scroll(&mut self, lines: i32) {
        let reach = i32::try_from(self.term.grid().history_size())
            .unwrap_or(i32::MAX)
            .min(MAX_SCROLL_REACH);
        self.term
            .scroll_display(Scroll::Delta(lines.clamp(-reach, reach)));
    }

    fn scroll_position(&self) -> (usize, usize) {
        let grid = self.term.grid();
        let history = grid.history_size();
        (grid.display_offset().min(history), history)
    }

    fn reset_scroll(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    fn pane_modes(&self) -> PaneModes {
        convert::pane_modes(*self.term.mode())
    }

    fn sync_open(&self) -> bool {
        false
    }

    fn release_sync(&mut self) {}
}
