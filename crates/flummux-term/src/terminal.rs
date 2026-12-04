//! The public face of the emulator.

use flummux_protocol::Cell;

use crate::alt::Stash;
use crate::cell::Pen;
use crate::charset::Charset;
use crate::cursor::Saved;
use crate::grid::Grid;
use crate::modes::DecModes;
use crate::perform::Performer;

/// A screen size in cells. Both dimensions are at least 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    /// Width in columns.
    pub cols: u16,
    /// Height in rows.
    pub rows: u16,
}

impl Size {
    /// A size of `cols` x `rows`, each raised to 1 if it is 0.
    pub fn new(cols: u16, rows: u16) -> Size {
        Size {
            cols: cols.max(1),
            rows: rows.max(1),
        }
    }
}

/// Limits on what a terminal keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    /// Lines kept in history once they scroll off the top of the screen.
    pub history: usize,
}

/// Where the cursor is and whether it is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    /// Zero-based row.
    pub row: u16,
    /// Zero-based column, never past the last one.
    pub col: u16,
    /// Whether the program shows the cursor and the view is on the live
    /// screen.
    pub visible: bool,
}

/// How much of the mouse a program asked to be told about.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MouseMode {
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

/// What the program asked of its terminal that changes the input it must
/// be sent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is a separate mode the program sets or resets on its own"
)]
pub struct Modes {
    /// Cursor keys send application sequences (DECCKM).
    pub app_cursor: bool,
    /// The keypad sends application sequences (DECKPAM).
    pub app_keypad: bool,
    /// Pastes are bracketed.
    pub bracketed_paste: bool,
    /// How much of the mouse is reported.
    pub mouse: MouseMode,
    /// Mouse reports use the SGR form.
    pub sgr_mouse: bool,
    /// Focus changes are reported.
    pub focus_events: bool,
    /// The alternate screen is shown.
    pub alt_screen: bool,
}

/// The cursor as the emulator tracks it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct CursorState {
    pub(crate) row: u16,
    pub(crate) col: u16,
    /// The last column was printed to, so the next printed character wraps
    /// to the next row first.
    pub(crate) pending_wrap: bool,
}

impl CursorState {
    /// The cursor moved back onto a screen of `size`, with no wrap pending.
    pub(crate) fn fitted(self, size: Size) -> CursorState {
        CursorState {
            row: self.row.min(size.rows - 1),
            col: self.col.min(size.cols - 1),
            pending_wrap: false,
        }
    }
}

/// The rows that scroll: `top..bottom`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Region {
    pub(crate) top: u16,
    pub(crate) bottom: u16,
}

impl Region {
    /// The whole of a screen `rows` high.
    pub(crate) fn full(rows: u16) -> Region {
        Region {
            top: 0,
            bottom: rows,
        }
    }

    /// Whether `row` scrolls with the region.
    pub(crate) fn contains(self, row: u16) -> bool {
        (self.top..self.bottom).contains(&row)
    }
}

/// Everything the terminal holds apart from the parser.
pub(crate) struct Emulator {
    pub(crate) grid: Grid,
    pub(crate) cursor: CursorState,
    /// The colours and attributes printed characters take.
    pub(crate) pen: Pen,
    pub(crate) config: Config,
    /// Whether each column is a tab stop.
    pub(crate) tabs: Vec<bool>,
    pub(crate) region: Region,
    pub(crate) modes: Modes,
    /// Printing shifts the rest of the row right instead of overwriting
    /// (IRM).
    pub(crate) insert: bool,
    /// Origin and wrap modes.
    pub(crate) dec: DecModes,
    /// What each of G0 to G3 is set to.
    pub(crate) charsets: [Charset; 4],
    /// The slot printed characters are drawn from: G0 or G1.
    pub(crate) shifted_to: usize,
    /// What a save last kept.
    pub(crate) saved: Saved,
    /// The last character that reached the printer, which REP repeats.
    /// Nothing else changes it, not even a reset.
    pub(crate) preceding: Option<char>,
    pub(crate) show_cursor: bool,
    /// The screen that is not on show: the primary one while the alternate
    /// one is, and the other way round.
    pub(crate) stash: Stash,
    pub(crate) replies: Vec<u8>,
    /// Cells written since the terminal was made, to prove work is bounded.
    #[cfg(test)]
    pub(crate) cells_written: u64,
}

/// Columns between the default tab stops.
const TAB_INTERVAL: usize = 8;

/// Fits `tabs` to `cols` columns, keeping the stops of the columns that
/// remain and giving new columns the default stops.
fn resize_tabs(tabs: &mut Vec<bool>, cols: u16) {
    let (old, cols) = (tabs.len(), usize::from(cols));
    tabs.truncate(cols);
    tabs.extend((old..cols).map(|col| col % TAB_INTERVAL == 0));
}

impl Emulator {
    fn new(size: Size, config: Config) -> Emulator {
        let mut tabs = Vec::new();
        resize_tabs(&mut tabs, size.cols);
        Emulator {
            grid: Grid::new(size.cols, size.rows),
            cursor: CursorState::default(),
            pen: Pen::default(),
            config,
            tabs,
            region: Region::full(size.rows),
            modes: Modes::default(),
            insert: false,
            dec: DecModes::default(),
            charsets: [Charset::Ascii; 4],
            shifted_to: 0,
            saved: Saved::default(),
            preceding: None,
            show_cursor: true,
            stash: Stash::new(size),
            replies: Vec::new(),
            #[cfg(test)]
            cells_written: 0,
        }
    }

    pub(crate) fn size(&self) -> Size {
        Size::new(self.grid.cols(), self.grid.rows())
    }

    /// Counts `n` cell writes.
    #[cfg(test)]
    pub(crate) fn wrote(&mut self, n: usize) {
        self.cells_written += u64::try_from(n).unwrap_or(u64::MAX);
    }

    /// Counts `n` cell writes, which only tests look at.
    #[cfg(not(test))]
    #[expect(
        clippy::unused_self,
        reason = "the count exists only in test builds, and callers must not differ between builds"
    )]
    pub(crate) fn wrote(&mut self, _: usize) {}

    fn resize(&mut self, size: Size) {
        self.grid.resize(size.cols, size.rows);
        resize_tabs(&mut self.tabs, size.cols);
        self.region = Region::full(size.rows);
        self.cursor = self.cursor.fitted(size);
        self.saved.cursor = self.saved.cursor.fitted(size);
        self.stash.resize(size);
    }

    /// RIS: everything but the character REP repeats and the replies not yet
    /// taken goes back to how a new terminal starts.
    pub(crate) fn reset(&mut self) {
        let fresh = Emulator::new(self.size(), self.config);
        *self = Emulator {
            preceding: self.preceding,
            replies: std::mem::take(&mut self.replies),
            #[cfg(test)]
            cells_written: self.cells_written,
            ..fresh
        };
    }
}

/// A terminal: a screen, the cursor and modes, fed by a program's output.
pub struct Terminal {
    parser: vte::Parser,
    emu: Emulator,
}

impl Terminal {
    /// A blank terminal of `size`.
    pub fn new(size: Size, config: Config) -> Terminal {
        Terminal {
            parser: vte::Parser::new(),
            emu: Emulator::new(Size::new(size.cols, size.rows), config),
        }
    }

    /// Applies a program's output. Returns the bytes the terminal answers
    /// with, to be written back to the program. A character or sequence split
    /// across two calls is applied once the second call completes it.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.parser
            .advance(&mut Performer { emu: &mut self.emu }, bytes);
        std::mem::take(&mut self.emu.replies)
    }

    /// Changes the screen size, cutting or padding rows and columns at the
    /// bottom and right.
    pub fn resize(&mut self, size: Size) {
        self.emu.resize(Size::new(size.cols, size.rows));
    }

    /// The screen size.
    pub fn size(&self) -> Size {
        self.emu.size()
    }

    /// The cells of row `row` of the view, left to right. A row past the
    /// bottom of the screen has none.
    pub fn view_row(&self, row: u16) -> &[Cell] {
        self.emu.grid.row(row).map_or(&[], |r| r.cells.as_slice())
    }

    /// The cursor as it should be drawn on the view.
    pub fn cursor(&self) -> Cursor {
        let (offset, _) = self.scroll_position();
        Cursor {
            row: self.emu.cursor.row,
            col: self.emu.cursor.col.min(self.emu.grid.cols() - 1),
            visible: self.emu.show_cursor && offset == 0,
        }
    }

    /// The modes the program has set.
    pub fn modes(&self) -> Modes {
        self.emu.modes
    }

    /// Would move the view `lines` back into history. There is no history
    /// yet, so the view is always the live screen and this does nothing.
    pub fn scroll(&mut self, lines: i32) {
        let _ = lines;
    }

    /// How far back the view is, and how many lines of history there are.
    /// There is no history yet, so this is always `(0, 0)`.
    pub fn scroll_position(&self) -> (usize, usize) {
        (0, 0)
    }

    /// Returns the view to the live screen. There is no history yet, so the
    /// view is always there and this does nothing.
    pub fn reset_scroll(&mut self) {}
}

#[cfg(test)]
mod tests;
