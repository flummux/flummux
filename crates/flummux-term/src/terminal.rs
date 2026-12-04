//! The public face of the emulator.

use std::sync::Arc;

use flummux_protocol::Cell;

use crate::alt::Stash;
use crate::cell::Pen;
use crate::charset::Charset;
use crate::cursor::Saved;
use crate::grid::{self, Grid, History, Row};
use crate::modes::DecModes;
use crate::perform::Performer;
use crate::reflow;
use crate::sync::Frozen;
use crate::utf8;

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
    /// The primary screen's history and view. The alternate screen has
    /// neither.
    pub(crate) history: History,
    pub(crate) replies: Vec<u8>,
    /// The view while a synchronized update is open.
    pub(crate) frozen: Option<Frozen>,
    /// How many freezes of the view have begun. A reset keeps it, so it
    /// never repeats a value a reader has seen.
    pub(crate) freezes: u64,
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
            history: History::new(config.history),
            replies: Vec::new(),
            frozen: None,
            freezes: 0,
            #[cfg(test)]
            cells_written: 0,
        }
    }

    pub(crate) fn size(&self) -> Size {
        Size::new(self.grid.cols(), self.grid.rows())
    }

    /// The line just above screen row `row`: the row before it, or, above
    /// the top row of the primary screen, the newest line of history.
    pub(crate) fn line_before(&mut self, row: u16) -> Option<&mut Row> {
        match row.checked_sub(1) {
            Some(above) => self.grid.row_mut(above),
            None if self.modes.alt_screen => None,
            None => self.history.rows.back_mut().map(Arc::make_mut),
        }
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

    /// Changes the size. The primary screen reflows, the alternate one is
    /// cut or padded; each keeps its cursor's row on screen. Tab stops keep
    /// the columns that remain, and the scroll region becomes the whole
    /// screen. A freeze of the view ends, unless the size is unchanged.
    fn resize(&mut self, size: Size) {
        if size == self.size() {
            return;
        }
        self.frozen = None;
        let mut none = History::new(0);
        let alt = self.modes.alt_screen;
        let (shown, hidden) = if alt {
            (&mut none, &mut self.history)
        } else {
            (&mut self.history, &mut none)
        };
        let mut screen = reflow::Screen {
            grid: &mut self.grid,
            cursor: &mut self.cursor,
            saved: &mut self.saved.cursor,
            history: shown,
            reflow: !alt,
        };
        reflow::resize(&mut screen, size);
        self.stash.resize(size, hidden, alt);
        resize_tabs(&mut self.tabs, size.cols);
        self.region = Region::full(size.rows);
    }

    /// The live cursor, kept to the last column; `visible` is whether the
    /// program shows it.
    pub(crate) fn cursor_shown(&self) -> Cursor {
        Cursor {
            row: self.cursor.row,
            col: self.cursor.col.min(self.grid.cols() - 1),
            visible: self.show_cursor,
        }
    }

    /// RIS: everything but the character REP repeats and the replies not yet
    /// taken goes back to how a new terminal starts.
    pub(crate) fn reset(&mut self) {
        let fresh = Emulator::new(self.size(), self.config);
        *self = Emulator {
            preceding: self.preceding,
            replies: std::mem::take(&mut self.replies),
            freezes: self.freezes,
            #[cfg(test)]
            cells_written: self.cells_written,
            ..fresh
        };
    }
}

/// The most bytes of one OSC string the parser keeps; the rest are dropped.
/// `Parser::new_with_size` exists only while vte's `std` feature is off, so
/// turning it on anywhere in the build (which would buffer OSC strings
/// without bound) fails to compile here.
const OSC_LIMIT: usize = 1024;

/// A terminal: a screen, the cursor and modes, fed by a program's output.
pub struct Terminal {
    parser: vte::Parser<OSC_LIMIT>,
    /// The start of a UTF-8 character the last feed ended in, at most three
    /// bytes, kept until the next feed completes it. The parser must never be
    /// handed a buffer that ends inside a character: vte 0.15's resumption of
    /// one (`Parser::advance_partial_utf8`) prints only the first character
    /// of what follows it in its four-byte window and drops the rest.
    held: Vec<u8>,
    emu: Emulator,
}

impl Terminal {
    /// A blank terminal of `size`.
    pub fn new(size: Size, config: Config) -> Terminal {
        Terminal {
            parser: vte::Parser::<OSC_LIMIT>::new_with_size(),
            held: Vec::new(),
            emu: Emulator::new(Size::new(size.cols, size.rows), config),
        }
    }

    /// Applies a program's output. Returns the bytes the terminal answers
    /// with, to be written back to the program. A character or sequence split
    /// across two calls is applied once the second call completes it.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        let joined;
        let bytes = if self.held.is_empty() {
            bytes
        } else {
            joined = [std::mem::take(&mut self.held).as_slice(), bytes].concat();
            &joined
        };
        let (ready, tail) = bytes.split_at(bytes.len() - utf8::incomplete_tail(bytes));
        self.held.extend_from_slice(tail);
        self.parser
            .advance(&mut Performer { emu: &mut self.emu }, ready);
        std::mem::take(&mut self.emu.replies)
    }

    /// Changes the screen size. On the primary screen, lines that wrapped
    /// are rejoined and wrapped again at the new width, history included,
    /// and the cursor stays on its character. The alternate screen is cut
    /// or padded at the right. Rows go from the top into history, or come
    /// back from it, to keep the cursor's row on screen; the view stays
    /// within history. A new size ends a freeze of the view; a resize to
    /// the size it already has changes nothing, so it leaves one open.
    pub fn resize(&mut self, size: Size) {
        self.emu.resize(Size::new(size.cols, size.rows));
    }

    /// The screen size.
    pub fn size(&self) -> Size {
        self.emu.size()
    }

    /// The screen the view shows, and how many lines of history it shows
    /// above it: the frozen screen while an update is open, the live one
    /// otherwise.
    fn view(&self) -> (&Grid, usize) {
        match &self.emu.frozen {
            Some(frozen) => frozen.view(&self.emu.history),
            None => (&self.emu.grid, self.scroll_position().0),
        }
    }

    /// The cells of row `row` of the view, left to right. While the view is
    /// back, its top rows are lines of history and the screen follows.
    /// While a synchronized update is open, that screen is as it was when
    /// the update began. A row past the bottom of the screen has none.
    pub fn view_row(&self, row: u16) -> &[Cell] {
        if row >= self.emu.grid.rows() {
            return &[];
        }
        let (grid, shown) = self.view();
        grid::view_row(grid, &self.emu.history, shown, row).map_or(&[], |r| r.cells.as_slice())
    }

    /// Whether the view is frozen: a synchronized update began (BSU) and
    /// has not ended. It ends with ESU, a reset, a change of size or
    /// [`Terminal::release_sync`]. Output, modes and replies are applied
    /// at once all the same; only the view waits.
    pub fn sync_open(&self) -> bool {
        self.emu.frozen.is_some()
    }

    /// Ends a freeze of the view, as for an update that took too long. The
    /// mode stays as the program set it, and the view stays live until the
    /// next BSU.
    pub fn release_sync(&mut self) {
        self.emu.frozen = None;
    }

    /// How many freezes of the view have begun, wrapping. A BSU while the
    /// view is frozen already begins none. So a caller that sees the count
    /// change across a feed knows a freeze began in it: the view is the
    /// screen as it stood then, a whole frame even though an update is
    /// open, and any update that was open before has ended.
    pub fn sync_epoch(&self) -> u64 {
        self.emu.freezes
    }

    /// The emulator, for tests that look inside it.
    #[cfg(test)]
    pub(crate) fn emulator(&self) -> &Emulator {
        &self.emu
    }

    /// The cursor as it should be drawn on the view: hidden while the view
    /// shows history, and where it was when an update began while one is
    /// open.
    pub fn cursor(&self) -> Cursor {
        let cursor = self
            .emu
            .frozen
            .as_ref()
            .map_or_else(|| self.emu.cursor_shown(), Frozen::cursor);
        Cursor {
            visible: cursor.visible && self.view().1 == 0,
            ..cursor
        }
    }

    /// The modes the program has set.
    pub fn modes(&self) -> Modes {
        self.emu.modes
    }

    /// Moves the view `lines` back into history, or towards the live screen
    /// when negative. The view stops at the oldest line and at the live
    /// screen. The alternate screen has no history, so there this does
    /// nothing. While an update is open it moves from the rows on show, and
    /// a view moved down to the frozen screen is live once the update ends.
    pub fn scroll(&mut self, lines: i32) {
        if self.emu.modes.alt_screen {
            return;
        }
        let history = &mut self.emu.history;
        let since = self
            .emu
            .frozen
            .as_ref()
            .and_then(|frozen| frozen.pushed_since(history))
            .unwrap_or(0);
        let shown = history.offset().saturating_sub(since);
        let shown = i64::try_from(shown).unwrap_or(i64::MAX);
        let target = usize::try_from(shown.saturating_add(i64::from(lines))).unwrap_or(0);
        history.set_offset(if target == 0 {
            0
        } else {
            target.saturating_add(since)
        });
    }

    /// How far back the view is, and how many lines of history there are.
    /// A view that is back moves with the lines output pushes into history,
    /// so it keeps showing the same lines. On the alternate screen this is
    /// `(0, 0)`; the primary screen's view is back where it was once the
    /// program leaves.
    ///
    /// This is always live, even while a synchronized update freezes the
    /// view. Until the update ends it can be ahead of what
    /// [`Terminal::view_row`] shows, by the lines pushed since it began.
    /// And if the view was frozen while back on the primary screen and the
    /// program enters the alternate one mid-update, the frozen view stays
    /// back while this reads `(0, 0)`, and [`Terminal::scroll`] and
    /// [`Terminal::reset_scroll`] do nothing until the freeze ends.
    pub fn scroll_position(&self) -> (usize, usize) {
        if self.emu.modes.alt_screen {
            (0, 0)
        } else {
            (self.emu.history.offset(), self.emu.history.len())
        }
    }

    /// Returns the view to the live screen. On the alternate screen, which
    /// is always live, this does nothing, and leaves the primary screen's
    /// view where it was.
    pub fn reset_scroll(&mut self) {
        if !self.emu.modes.alt_screen {
            self.emu.history.reset_view();
        }
    }
}

#[cfg(test)]
mod tests;
