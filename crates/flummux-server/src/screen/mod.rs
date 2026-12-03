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
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "only tests read a screen's size back")
    )]
    fn size(&self) -> Size;
    /// Copies out the visible screen.
    fn snapshot(&self) -> Snapshot;
    /// Everything the program running in the pane asked of its terminal that
    /// changes what input must be sent.
    fn pane_modes(&self) -> PaneModes;
}

/// How much of the mouse a program asked to be told about.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum MouseReport {
    /// Nothing.
    #[default]
    Off,
    /// Presses, releases and the wheel.
    Click,
    /// Those, and movement while a button is held.
    Drag,
    /// Those, and all movement.
    Motion,
}

/// What the program in a pane asked of its terminal, apart from how it is
/// drawn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct PaneModes {
    /// Modes that change the bytes keys send.
    pub(crate) term: TermModes,
    /// How much of the mouse it wants.
    pub(crate) mouse: MouseReport,
    /// Whether it wants mouse reports in the SGR form.
    pub(crate) sgr_mouse: bool,
    /// Whether it wants to be told when the terminal gains or loses focus.
    pub(crate) focus_events: bool,
    /// Whether it is on the alternate screen.
    pub(crate) alt_screen: bool,
}

/// Creates the default emulator.
pub(crate) fn new_screen(size: Size) -> Box<dyn Screen> {
    Box::new(AlacrittyScreen::new(size))
}

/// Rows the scratch screen of [`line_cells`] has: a line of `cols`
/// characters, each at most two cells wide, wraps onto at most two more.
const LINE_ROWS: u16 = 3;

/// The cells of `text` laid out on one row of `cols` columns, as a terminal
/// would draw it: wide characters take a `Wide` cell and its spacer,
/// combining marks stay on their cell, and text past the row is cut. A wide
/// character that would straddle the end of the row is left out. Control
/// characters become spaces, so the text can never act as an escape sequence.
pub(crate) fn line_cells(text: &str, cols: u16) -> Vec<Cell> {
    if cols == 0 {
        return Vec::new();
    }
    let plain: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(usize::from(cols))
        .collect();
    let mut screen = new_screen(Size::new(cols, LINE_ROWS));
    screen.feed(plain.as_bytes());
    let mut cells = screen.snapshot().cells;
    cells.truncate(usize::from(cols));
    cells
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
        let config = Config {
            scrolling_history: 0,
            ..Config::default()
        };
        let term = Term::new(config, &Dims(size), replies.clone());
        AlacrittyScreen {
            term,
            parser: Processor::new(),
            replies,
            size,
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
    /// Enforces the per-cell combining-mark limit on the visible grid. The
    /// emulator stores every mark it is fed, so a pane could otherwise grow the
    /// daemon's memory without bound. Marks attach to the cell before the
    /// cursor, so one read overshoots by at most its own size before this trims
    /// it.
    ///
    /// TODO: revisit when `alacritty_terminal` is next updated. 0.26.0 has no
    /// per-cell limit, but upstream's development branch fixes "unbounded
    /// per-cell memory usage for zero-width cells". Once a release with that
    /// fix is pinned, this workaround (and `convert::cap_zerowidth`) can go,
    /// and scrollback (disabled in `AlacrittyScreen::new` because history
    /// escapes this cap) can be turned back on.
    fn cap_zerowidth(&mut self) {
        let grid = self.term.grid_mut();
        for line in 0..grid.screen_lines() {
            let Ok(line) = i32::try_from(line) else { break };
            for col in 0..grid.columns() {
                convert::cap_zerowidth(&mut grid[Point::new(Line(line), Column(col))]);
            }
        }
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
        if self.size.cols == 1 {
            self.parser.advance(&mut self.term, &ascii_only(bytes));
        } else {
            self.parser.advance(&mut self.term, bytes);
        }
        self.cap_zerowidth();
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
                visible: mode.contains(TermMode::SHOW_CURSOR),
            },
            modes: convert::modes(mode),
        }
    }

    fn pane_modes(&self) -> PaneModes {
        convert::pane_modes(*self.term.mode())
    }
}

#[cfg(test)]
mod tests;
