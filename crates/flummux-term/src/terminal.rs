//! The public face of the emulator.

use flummux_types::{Cell, Cursor, CursorStyle, HostColors, MouseReport};

use crate::alt::{self, Stash, Switch};
use crate::cell::Pen;
use crate::charset::Charset;
use crate::cursor::Saved;
use crate::edit;
use crate::grid::{self, Grid, History, Row};
use crate::modes::DecModes;
use crate::notification;
use crate::reflow;
use crate::rename::NameString;
use crate::scrollback::Scrollback;
use crate::sync::Frozen;

mod feed;
mod text;

pub use feed::Fed;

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
    /// The most lines kept in history.
    pub history: usize,
}

/// What the program asked of its terminal that changes the input it must
/// be sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    pub mouse: MouseReport,
    /// Mouse reports use the SGR form.
    pub sgr_mouse: bool,
    /// Mouse reports carry coordinates as UTF-8 (1005). Setting it clears
    /// `sgr_mouse`, and setting that clears it.
    pub utf8_mouse: bool,
    /// Focus changes are reported.
    pub focus_events: bool,
    /// The alternate screen is shown.
    pub alt_screen: bool,
    /// The wheel sends cursor keys on the alternate screen (1007).
    pub alternate_scroll: bool,
}

impl Default for Modes {
    fn default() -> Modes {
        Modes {
            app_cursor: false,
            app_keypad: false,
            bracketed_paste: false,
            mouse: MouseReport::Off,
            sgr_mouse: false,
            utf8_mouse: false,
            focus_events: false,
            alt_screen: false,
            alternate_scroll: true,
        }
    }
}

/// The cursor as the emulator tracks it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct CursorState {
    pub(crate) row: u16,
    pub(crate) col: u16,
    /// The last column was printed to, so the next printed character wraps
    /// to the next row first.
    pub(crate) pending_wrap: bool,
    /// That wrap was left by printing with wrap mode off. As in tmux, the
    /// cursor is then on the character in the last column when the width
    /// changes, and after it otherwise (X30). Means nothing while no wrap is
    /// pending.
    pub(crate) on_char: bool,
}

impl CursorState {
    /// Whether it is at the top left with no wrap pending.
    pub(crate) fn is_home(self) -> bool {
        (self.row, self.col, self.pending_wrap) == (0, 0, false)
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
    /// The cursor's shape and blink, which both screens share.
    pub(crate) cursor_style: CursorStyle,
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
    /// How many bells the program rang. A reset keeps it, so it never
    /// repeats a value a reader has seen.
    pub(crate) bells: u64,
    /// Cells written since the terminal was made: what a feed's budget is
    /// charged. [`Emulator::homed_at`] is compared with it, so only what
    /// writes cells may add to it.
    pub(crate) cells_written: u64,
    /// What [`Emulator::cells_written`] was when CUP or HVP last moved the
    /// cursor, if that was to the top left. While the two are equal no cell
    /// was written since, which tells a program's clear from a prompt drawn
    /// again on the top row (X41). A combining mark added to a cell is not
    /// counted, so it may have come since.
    pub(crate) homed_at: Option<u64>,
    /// The title the program last set with OSC 0 or 2.
    pub(crate) title: String,
    /// The text the program last put on the clipboard with OSC 52, until
    /// it is taken.
    pub(crate) clipboard: Option<String>,
    /// Title and text of each notification the program finished, oldest
    /// first, until they are taken.
    pub(crate) notifications: Vec<(String, String)>,
    /// The OSC 99 notification of which more parts are to come.
    pub(crate) unfinished: Option<notification::Unfinished>,
    /// The name string `ESC k` opened, while it is open.
    pub(crate) naming: Option<NameString>,
    /// The latest name string that ended, until it is taken.
    pub(crate) window_name: Option<String>,
    /// What the program is told of the colours it is drawn in.
    pub(crate) host_colors: HostColors,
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
            cursor_style: CursorStyle::default(),
            stash: Stash::new(size),
            history: History::new(config.history),
            replies: Vec::new(),
            frozen: None,
            freezes: 0,
            bells: 0,
            cells_written: 0,
            homed_at: None,
            title: String::new(),
            clipboard: None,
            notifications: Vec::new(),
            unfinished: None,
            naming: None,
            window_name: None,
            host_colors: HostColors::default(),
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
            None => self.history.newest_mut(),
        }
    }

    /// Counts `n` cell writes.
    pub(crate) fn wrote(&mut self, n: usize) {
        self.cells_written = self
            .cells_written
            .saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
    }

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
            style: self.cursor_style,
        }
    }

    /// The cursor's style once the terminal starts afresh: the shape the
    /// program chose, not blinking (X40), or the terminal's own cursor.
    fn style_after_reset(&self) -> CursorStyle {
        match self.cursor_style {
            CursorStyle::Shaped { .. } => self.cursor_style.with_blinking(false),
            CursorStyle::Default | CursorStyle::DefaultShape { .. } => CursorStyle::Default,
        }
    }

    /// RIS: the rows in use on the primary screen move into history, which
    /// is kept, as in tmux (X37), and the view returns to the live screen.
    /// The lines in history then stay there when the pane grows (X39).
    /// Everything else but the character REP repeats, the title, the
    /// cursor's shape (X40), the host's colours, the replies, clipboard,
    /// notifications and window name not yet taken and the counts of freezes,
    /// bells and cell writes goes back to how a new terminal starts, so the
    /// primary screen is on show. It is charged a screen of cell writes.
    pub(crate) fn reset(&mut self) {
        alt::leave(self, Switch::Plain);
        edit::retire_screen(self);
        self.history.set_offset(0);
        let config = Config {
            history: self.history.limit(),
        };
        let fresh = Emulator::new(self.size(), config);
        *self = Emulator {
            history: std::mem::replace(&mut self.history, History::new(0)),
            preceding: self.preceding,
            replies: std::mem::take(&mut self.replies),
            freezes: self.freezes,
            bells: self.bells,
            cells_written: self.cells_written,
            title: std::mem::take(&mut self.title),
            clipboard: self.clipboard.take(),
            notifications: std::mem::take(&mut self.notifications),
            window_name: std::mem::take(&mut self.window_name),
            host_colors: self.host_colors,
            cursor_style: self.style_after_reset(),
            ..fresh
        };
    }
}

/// The most bytes of one OSC string the parser keeps, its `;` separators
/// not counted; the rest are dropped. It holds an OSC 52 carrying 49,149
/// bytes of text. The parser keeps this buffer inline, so every terminal
/// holds 64 KiB for it. `Parser::new_with_size` exists only while vte's
/// `std` feature is off, so turning it on anywhere in the build (which
/// would buffer OSC strings without bound) fails to compile here.
pub(crate) const OSC_LIMIT: usize = 65_536;

/// Whether an OSC string, split at `;`, filled [`OSC_LIMIT`], so that its
/// end may have been dropped.
pub(crate) fn filled(params: &[&[u8]]) -> bool {
    params.iter().map(|param| param.len()).sum::<usize>() >= OSC_LIMIT
}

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

    /// A blank terminal of `size` for a new program to take over from this
    /// one's. It takes nothing from this terminal but the shape of the
    /// cursor, not blinking, as after a reset.
    #[must_use]
    pub fn renewed(&self, size: Size, config: Config) -> Terminal {
        let mut fresh = Terminal::new(size, config);
        fresh.emu.cursor_style = self.emu.style_after_reset();
        fresh
    }

    /// Sets the colours OSC 10 and 11 queries in later feeds are answered with.
    /// A new terminal knows none and answers neither.
    pub fn set_host_colors(&mut self, colors: HostColors) {
        self.emu.host_colors = colors;
    }

    /// Applies all of a program's output. Returns the bytes the terminal
    /// answers with, to be written back to the program. A character or
    /// sequence split across two calls is applied once the second call
    /// completes it.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.feed_within(bytes, usize::MAX).replies
    }

    /// Changes the screen size. On the primary screen, lines that wrapped
    /// are rejoined and wrapped again at the new width, history included,
    /// and the cursor stays on its character. Rows added by a narrower width
    /// take the blank rows under the cursor before text that was on the screen
    /// at the wider width goes into history (X46), and widening gives them back
    /// before older lines come down (X52). Where no blank row is left, rows
    /// with text go from the bottom, as when the rows shrink, if text of the
    /// cursor's own line that was on the wider screen would otherwise go into
    /// history (X53). When widening joins the cursor's line onto the newest line
    /// of history, that line comes back onto the screen with the cursor (X27).
    /// If the rest of the cursor's line keeps cells and there is no blank row
    /// at the bottom of the screen to make room, its character stays in history
    /// and the cursor goes to the top left instead. The alternate screen is cut
    /// or padded at the right; widening it moves a cursor waiting to wrap to
    /// the column after the character it is on, so the next character lands
    /// there as on the primary screen (X30), unless a wide character widened
    /// from one column fills the row (X2). Narrowing it past the cursor leaves
    /// the cursor waiting to wrap. A cursor that printed in the last column
    /// with wrap mode off stays on the character there. Rows go from the top
    /// into history, or come back from it, to keep the cursor's row on screen.
    /// Only lines that left the screen after it was last cleared, by ED 2, a
    /// reset or ED 0 from the top left (X41), come back; the lines in history
    /// by then stay there, and blank rows at the bottom fill the screen (X39).
    /// When the rows change, a saved cursor moves with its row too. When the
    /// width changes it goes with its character, or to the top left when that
    /// left the screen, and never changes where lines go (X50); on the
    /// alternate screen, which is cut, it keeps its row and stops at the last
    /// column. A view scrolled back keeps the line at its top on its top row
    /// as far as the history allows (X26): it shows the oldest line kept if
    /// that line is dropped, and the live screen when too few rows are left
    /// under it. A new size ends a freeze of the view; a resize to the size it
    /// already has changes nothing, so it leaves one open.
    ///
    /// Wide characters are kept in a screen of one column, each in a single
    /// cell, and get their second column back when the screen widens (X2).
    /// The alternate screen, cut and not reflowed, keeps only those that
    /// were in its first column.
    /// On either screen, one that fills a row of two columns then leaves no
    /// column after it, so a cursor waiting to wrap there goes on waiting.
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
    ///
    /// A line of history holds only its cells up to the last that is not
    /// a default blank or that carries an end, so its slice can be shorter
    /// than the width: the cells it leaves out, up to the width, are default
    /// blanks.
    ///
    /// In a screen of one column a wide character is a `Wide` cell with no
    /// spacer after it (X2). At any other width the spacer is there.
    pub fn view_row(&self, row: u16) -> &[Cell] {
        if row >= self.emu.grid.rows() {
            return &[];
        }
        let (grid, shown) = self.view();
        grid::view_row(grid, &self.emu.history, shown, row).map_or(&[], |r| r.cells.as_slice())
    }

    /// The cells of row `row` of the screen, as [`Terminal::view_row`] gives
    /// them for a view that is not back in history. While a synchronized
    /// update is open, that screen is as it was when the update began. A row
    /// past the bottom has none.
    pub fn live_row(&self, row: u16) -> &[Cell] {
        self.view().0.row(row).map_or(&[], |r| r.cells.as_slice())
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

    /// How many bells the program rang, wrapping: each BEL (0x07) it sent as
    /// a control. A BEL that ends an OSC string is not one. A reset keeps
    /// the count, so a caller that sees it change across a feed knows bells
    /// rang in it.
    pub fn bells(&self) -> u64 {
        self.emu.bells
    }

    /// The emulator, for tests and the fuzz body that look inside it.
    pub(crate) fn emulator(&self) -> &Emulator {
        &self.emu
    }

    /// The title the program last set with OSC 0 or 2, at most
    /// [`MAX_TITLE_BYTES`](crate::MAX_TITLE_BYTES) bytes. It is empty until
    /// the program sets one. A reset keeps it, and the primary and alternate
    /// screens share it.
    pub fn title(&self) -> &str {
        &self.emu.title
    }

    /// The text the program put on the clipboard with OSC 52 since the last
    /// take, the newest if it set it more than once; `None` if it set none.
    /// A reset keeps it until it is taken.
    pub fn take_clipboard(&mut self) -> Option<String> {
        self.emu.clipboard.take()
    }

    /// Title and text of each notification the program finished with OSC 9,
    /// OSC 99 or OSC 777 since the last take, oldest first. Either may be
    /// empty, and each is at most [`MAX_TITLE_BYTES`](crate::MAX_TITLE_BYTES)
    /// bytes. At most 8 wait; the ones after them are dropped. A reset keeps
    /// them until they are taken.
    pub fn take_notifications(&mut self) -> Vec<(String, String)> {
        std::mem::take(&mut self.emu.notifications)
    }

    /// The name the program finished with `ESC k` since the last call; the
    /// latest wins. It is at most [`MAX_TITLE_BYTES`](crate::MAX_TITLE_BYTES)
    /// bytes and empty for a name string with no text. The string is never
    /// drawn (X35).
    pub fn take_window_name(&mut self) -> Option<String> {
        self.emu.window_name.take()
    }

    /// The cursor as it should be drawn on the view: hidden while the view
    /// shows history, and where it was, in the style it had, when an update
    /// began while one is open.
    pub fn cursor(&self) -> Cursor {
        let cursor = self.live_cursor();
        Cursor {
            visible: cursor.visible && self.view().1 == 0,
            ..cursor
        }
    }

    /// The cursor of the screen [`Terminal::live_row`] reads: as
    /// [`Terminal::cursor`] gives it for a view that is not back in history.
    pub fn live_cursor(&self) -> Cursor {
        self.emu
            .frozen
            .as_ref()
            .map_or_else(|| self.emu.cursor_shown(), Frozen::cursor)
    }

    /// A frozen copy of the lines: the history, unless the alternate screen
    /// is on show, followed by the live screen (never the view held for a
    /// synchronized update), with the live cursor. Later output, eviction
    /// from history and clears do not change it.
    #[must_use]
    pub fn scrollback(&self) -> Scrollback {
        let emu = &self.emu;
        let history = if emu.modes.alt_screen {
            None
        } else {
            Some(emu.history.rows().iter().cloned())
        };
        let cursor = emu.cursor_shown();
        Scrollback::new(
            history.into_iter().flatten(),
            emu.grid.shared_rows(),
            emu.grid.cols(),
            (cursor.row, cursor.col),
        )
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
            self.emu.history.set_offset(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use flummux_types::{Cell, Color};

    use super::CursorState;
    use crate::cell::Pen;
    use crate::grid::Row;
    use crate::testing::{CONFIG, at, cell, term, text};
    use crate::{Size, Terminal, char_width};

    #[test]
    fn plain_text_lands_on_the_first_row() {
        let t = term(10, 3, b"hello");
        assert_eq!(text(&t, 0), "hello");
        assert_eq!(at(&t), (0, 5));
    }

    #[test]
    fn text_wraps_at_the_last_column() {
        let t = term(5, 3, b"abcdefg");
        assert_eq!(text(&t, 0), "abcde");
        assert_eq!(text(&t, 1), "fg");
    }

    #[test]
    fn crlf_moves_to_the_next_line() {
        let t = term(10, 3, b"a\r\nb");
        assert_eq!(text(&t, 0), "a");
        assert_eq!(text(&t, 1), "b");
    }

    #[test]
    fn a_line_feed_at_the_bottom_scrolls() {
        let t = term(3, 2, b"1\r\n2\r\n3");
        assert_eq!(text(&t, 0), "2");
        assert_eq!(text(&t, 1), "3");
    }

    #[test]
    fn a_line_feed_keeps_a_pending_wrap() {
        let t = term(5, 3, b"abcde\nx");
        assert_eq!(text(&t, 1), "");
        assert_eq!(text(&t, 2), "x");
    }

    #[test]
    fn backspace_steps_back_and_cancels_a_pending_wrap() {
        let t = term(3, 2, b"abc\x08z");
        assert_eq!(text(&t, 0), "abz");
        assert_eq!(at(&t), (0, 2));
    }

    #[test]
    fn a_tab_moves_to_the_next_stop_and_marks_the_blank_it_leaves() {
        let t = term(20, 2, b"a\tb");
        assert_eq!(cell(&t, 0, 1).ch, '\t');
        assert_eq!(cell(&t, 0, 8).ch, 'b');
        assert_eq!(at(&t), (0, 9));
    }

    #[test]
    fn x21_cbt_with_no_stop_to_the_left_goes_to_the_first_column() {
        let t = term(10, 2, b"\x1b[3g\x1b[1;6H\x1b[Zx");
        assert_eq!(text(&t, 0), "x");
        let t = term(10, 2, b"\x1b[1;3H\x1b[0g\x1b[1;6H\x1b[Zx");
        assert_eq!(text(&t, 0), "x");
    }

    #[test]
    fn cbt_stops_at_the_stop_to_the_left() {
        let t = term(20, 2, b"\x1b[1;13H\x1b[Zx");
        assert_eq!(text(&t, 0), "        x");
    }

    #[test]
    fn a_tab_stops_at_the_last_column() {
        let t = term(10, 2, b"\t\t\t");
        assert_eq!(at(&t), (0, 9));
    }

    #[test]
    fn invalid_utf8_prints_replacement() {
        let t = term(10, 2, b"a\xffb");
        assert_eq!(text(&t, 0), "a\u{FFFD}b");
    }

    #[test]
    fn utf8_split_across_feeds_prints_once() {
        let bytes = "é".as_bytes();
        let mut t = term(10, 2, &bytes[..1]);
        t.feed(&bytes[1..]);
        assert_eq!(text(&t, 0), "é");
        assert_eq!(at(&t), (0, 1));
    }

    /// X19: vte, and alacritty with it, drops the `x` when the read that
    /// completes a split character also cuts the next one.
    #[test]
    fn a_character_after_a_completed_split_one_is_kept() {
        let mut t = term(10, 2, b"\xe4\xb8");
        t.feed(b"\xad\xcc");
        t.feed(b"\x81x\xe4\xb8\xad\xcc\x82\xcc\x83");
        assert_eq!(text(&t, 0), "中 x中");
    }

    #[test]
    fn an_unterminated_osc_then_text_still_prints() {
        let mut t = term(10, 2, b"\x1b]0;");
        t.feed(&vec![b'a'; 10 << 20]);
        t.feed(b"\x07hi");
        assert!(text(&t, 0).starts_with("hi"), "{:?}", text(&t, 0));
    }

    #[test]
    fn a_lead_byte_then_ascii_in_the_next_feed_prints_a_replacement() {
        let mut t = term(10, 2, b"a\xe4");
        t.feed(b"b");
        assert_eq!(text(&t, 0), "a\u{FFFD}b");
    }

    #[test]
    fn zero_sizes_are_clamped() {
        let t = Terminal::new(Size::new(0, 0), CONFIG);
        assert_eq!(t.size(), Size { cols: 1, rows: 1 });
    }

    #[test]
    fn char_width_basics() {
        assert_eq!(char_width('a'), 1);
        assert_eq!(char_width('中'), 2);
        assert_eq!(char_width('\u{301}'), 0);
        assert_eq!(char_width('\u{7}'), 0);
    }

    #[test]
    fn resize_pads_with_blank_cells() {
        let mut t = term(3, 2, b"abc");
        t.resize(Size::new(5, 4));
        assert_eq!(text(&t, 0), "abc");
        assert_eq!(t.view_row(3).len(), 5);
        assert_eq!(at(&t), (0, 3));
    }

    #[test]
    fn resize_blanks_a_wide_char_cut_in_half() {
        let mut t = term(4, 2, "\x1b[?1049ha中".as_bytes());
        t.resize(Size::new(2, 2));
        assert_eq!(cell(&t, 0, 1), &Cell::default());
    }

    #[test]
    fn a_row_past_the_bottom_is_empty() {
        let t = term(4, 2, b"");
        assert_eq!(t.view_row(2).len(), 0);
    }

    /// The first character of a row, a blank if it has no cells.
    fn first(row: &[Cell]) -> char {
        row.first().map_or(' ', |cell| cell.ch)
    }

    #[test]
    fn the_live_screen_ignores_the_scroll_offset() {
        let mut t = term(10, 2, b"a\r\nb\r\nc");
        t.scroll(1);
        assert_eq!(first(t.view_row(0)), 'a');
        assert_eq!((first(t.live_row(0)), first(t.live_row(1))), ('b', 'c'));
        assert!(!t.cursor().visible);
        let live = t.live_cursor();
        assert_eq!((live.row, live.col, live.visible), (1, 1, true));
    }

    #[test]
    fn the_live_screen_waits_for_a_held_update() {
        let mut t = term(10, 2, b"one");
        t.feed(b"\x1b[?2026h\r\x1b[2Ktwo!");
        assert_eq!(first(t.live_row(0)), 'o');
        assert_eq!(t.live_cursor().col, 3);
        t.feed(b"\x1b[?2026l");
        assert_eq!(first(t.live_row(0)), 't');
        assert_eq!(t.live_cursor().col, 4);
    }

    #[test]
    fn a_live_row_past_the_bottom_is_empty() {
        assert_eq!(term(4, 2, b"").live_row(2).len(), 0);
    }

    #[test]
    fn printing_past_the_end_marks_the_row_wrapped() {
        let t = term(5, 3, b"abcdefg");
        assert!(t.emu.grid.row(0).is_some_and(Row::wraps));
        assert!(t.emu.grid.row(1).is_some_and(|r| !r.wraps()));
    }

    #[test]
    fn printing_into_the_last_column_clears_wrapped() {
        let mut t = term(5, 3, b"abcdefg");
        t.emu.cursor = CursorState {
            row: 0,
            col: 4,
            ..CursorState::default()
        };
        t.feed(b"x");
        assert!(t.emu.grid.row(0).is_some_and(|r| !r.wraps()));
    }

    /// Counts write cells, so only the sequences that write cells
    /// (`@ P X L M S T` and REP) are tested by it. The motion and tab
    /// sequences (`A B C D I Z`) write none and pass trivially; the golden
    /// corpus checks where their counts leave the cursor.
    #[test]
    fn huge_counts_do_bounded_work() {
        let mut inputs: Vec<Vec<u8>> = b"@PXLMSTIZABCD"
            .iter()
            .map(|&f| [b"\x1b[65535".as_slice(), &[f]].concat())
            .collect();
        inputs.push(b"a\x1b[65535b".to_vec());
        for bytes in inputs {
            let t = term(80, 24, &bytes);
            assert!(
                t.emu.cells_written <= 80 * 24 + 1,
                "{:?} wrote {} cells",
                String::from_utf8_lossy(&bytes),
                t.emu.cells_written
            );
        }
    }

    /// In insert mode each row's cells move once and the copies are then
    /// written, so REP costs two screens of writes, plus a row for the first
    /// character's own insert.
    #[test]
    fn huge_rep_counts_in_insert_mode_do_bounded_work() {
        let inputs: [&[u8]; 2] = [b"\x1b[4ha\x1b[65535b", "\x1b[4h中\x1b[65535b".as_bytes()];
        for bytes in inputs {
            let t = term(80, 24, bytes);
            assert!(
                t.emu.cells_written <= 2 * 80 * 24 + 80 + 2,
                "{:?} wrote {} cells",
                String::from_utf8_lossy(bytes),
                t.emu.cells_written
            );
        }
    }

    #[test]
    fn resize_keeps_custom_tab_stops_and_adds_defaults() {
        let mut t = term(10, 2, b"\x1b[3g\x1b[4G\x1bH");
        t.resize(Size::new(20, 2));
        t.feed(b"\r\ta\tb");
        assert_eq!(cell(&t, 0, 3).ch, 'a');
        assert_eq!(cell(&t, 0, 16).ch, 'b');
    }

    #[test]
    fn scrolling_fills_with_the_pen_background() {
        let mut t = term(4, 3, b"a");
        t.emu.pen.bg = Color::Indexed(4);
        t.feed(b"\x1b[S\x1b[T");
        assert_eq!(cell(&t, 0, 0).bg, Color::Indexed(4));
        assert_eq!(cell(&t, 2, 3).bg, Color::Default);
    }

    #[test]
    fn save_and_restore_keep_the_position_pen_sets_and_pending_wrap() {
        let mut t = term(5, 3, b"abcde\x1b(0");
        t.emu.pen.fg = Color::Indexed(2);
        t.feed(b"\x1b7");
        t.emu.pen.fg = Color::Default;
        t.feed(b"\x1b(B\x1b[3;3H\x1b8q");
        assert_eq!(at(&t), (1, 1));
        assert_eq!(cell(&t, 1, 0).ch, '─');
        assert_eq!(cell(&t, 1, 0).fg, Color::Indexed(2));
    }

    #[test]
    fn restore_with_nothing_saved_homes_the_cursor_and_clears_the_pen() {
        let mut t = term(5, 3, b"\x1b[3;3H");
        t.emu.pen.fg = Color::Indexed(2);
        t.feed(b"\x1b8x");
        assert_eq!(at(&t), (0, 1));
        assert_eq!(cell(&t, 0, 0).fg, Color::Default);
    }

    /// X12: alacritty saves neither the shift nor origin mode.
    #[test]
    fn x12_save_keeps_the_shift_and_origin_mode() {
        let t = term(10, 5, b"\x1b)0\x1b[2;4r\x1b7\x0e\x1b[?6h\x1b8\x1b[1;1HqA");
        assert_eq!(text(&t, 0), "qA");
        let t = term(
            10,
            5,
            b"\x1b)0\x1b[2;4r\x1b[?6h\x0e\x1b7\x0f\x1b[?6l\x1b8qA\x1b[1;1HX",
        );
        assert_eq!(text(&t, 1), "XA");
        let t = term(10, 5, b"\x1b[2;4r\x1b[?6l\x1b7\x1b[?6h\x1b8\x1b[1;1Hx");
        assert_eq!(text(&t, 0), "x");
    }

    #[test]
    fn reset_restores_every_default() {
        let mut t = term(
            10,
            5,
            b"\x1b[2;4r\x1b[?6h\x1b[?7l\x1b[4h\x1b[3g\x1b[3;3H\x1b7\x1b(0\x1b)0\x0eq",
        );
        t.emu.pen.fg = Color::Indexed(2);
        t.feed(b"\x1bc");
        assert_eq!(at(&t), (0, 0));
        assert_eq!(t.emu.pen, Pen::default());
        t.feed(b"abcdefghijklmn\x1b[1;1H\ta");
        assert_eq!(text(&t, 0), "abcdefghaj");
        assert_eq!(text(&t, 1), "klmn");
        t.feed(b"\x1b[5;1H\n\x1b8q");
        assert_eq!(text(&t, 0), "qlmn");
    }

    #[test]
    fn reset_clears_the_screen_and_a_pending_wrap() {
        let t = term(5, 3, b"abcde\x1bcx");
        assert_eq!(text(&t, 0), "x");
        assert_eq!(text(&t, 1), "");
    }

    #[test]
    fn reset_keeps_the_character_rep_repeats() {
        let t = term(10, 2, b"a\x1bc\x1b[3b");
        assert_eq!(text(&t, 0), "aaa");
    }

    #[test]
    fn history_keeps_each_row_as_it_was() {
        let mut t = Terminal::new(Size::new(4, 2), CONFIG);
        t.feed("abcde\u{301}\r\n\r\n\r\n".as_bytes());
        let oldest = &t.emu.history.rows()[0];
        assert!(oldest.wraps());
        assert_eq!(oldest.cells[3].ch, 'd');
        assert!(!t.emu.history.rows()[1].wraps());
        assert_eq!(
            t.emu.history.rows()[1].cells[0].zerowidth.as_slice(),
            ['\u{301}']
        );
    }

    #[test]
    fn su_and_sd_with_huge_counts_cost_one_region() {
        for bytes in [&b"\x1b[65535S"[..], b"\x1b[65535T"] {
            let t = term(80, 24, bytes);
            assert_eq!(t.emu.cells_written, 80 * 24, "{bytes:?}");
        }
    }

    #[test]
    fn a_bel_rings_and_one_ending_an_osc_does_not() {
        let mut t = Terminal::new(Size::new(10, 2), CONFIG);
        t.feed(b"a\x07b\x07");
        assert_eq!(t.bells(), 2);
        t.feed(b"\x1b]2;title\x07");
        assert_eq!(t.bells(), 2);
        t.feed(b"\x07\x1bc");
        assert_eq!(t.bells(), 3, "a reset keeps the count");
    }

    #[test]
    fn blank_rows_scrolled_into_history_stay_shared() {
        let t = term(4, 3, b"\x1b[3S\x1b[3S");
        let rows = t.emu.history.rows();
        assert_eq!(rows.len(), 6);
        assert_eq!(rows[3].cells.len(), 0);
        assert!(
            rows.iter()
                .skip(3)
                .all(|row| std::sync::Arc::ptr_eq(row, &rows[3]))
        );
    }
}
