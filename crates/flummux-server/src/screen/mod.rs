//! Terminal emulation behind our own trait.
//!
//! Panes run on `flummux-term` through [`TermScreen`]; callers see only
//! protocol types, and no `flummux-term` type leaves this module.

mod frozen;
#[cfg(test)]
mod golden;
mod term;

use std::ops::Range;

pub(crate) use flummux_protocol::MouseReport;
use flummux_protocol::{Cell, CellWidth, Cursor, HostColors, Marks, Size, TermModes};
#[cfg(test)]
pub(crate) use flummux_term::MAX_TITLE_BYTES;
pub(crate) use flummux_term::{char_width, joined_width};

pub(crate) use frozen::FrozenLines;
#[cfg(test)]
pub(crate) use frozen::frozen_lines;
use term::TermScreen;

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

/// What stands for a wide character in a row of one column.
const TOO_WIDE: char = '?';

/// Appends `row` to `cells` as a pane `cols` wide shows it: cut to that
/// width, or filled up with blanks.
///
/// A wide character whose second column is not there to show is never drawn
/// half. Alone in what is shown of the row, it is a `?` in its colours and
/// attributes, without its marks (X2): the pane is one column wide, or was
/// when copy mode copied the row. After other cells, cut by the pane's edge,
/// it is a blank.
pub(crate) fn push_row(cells: &mut Vec<Cell>, row: &[Cell], cols: u16) {
    let cols = usize::from(cols);
    let start = cells.len();
    let shown = &row[..row.len().min(cols)];
    cells.extend_from_slice(shown);
    if let Some(last) = cells[start..].last_mut()
        && last.width == CellWidth::Wide
    {
        if shown.len() == 1 {
            last.ch = TOO_WIDE;
            last.zerowidth = Marks::new();
            last.width = CellWidth::Normal;
        } else {
            *last = Cell::blank();
        }
    }
    cells.resize(start + cols, Cell::blank());
}

/// How many cells one turn of a pane's output may write. A turn stops after
/// the step that spends it.
pub(crate) const FEED_BUDGET: usize = 65_536;

/// Everything one [`Screen::feed_within`] caused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Fed {
    /// How many bytes of the input were taken. The rest is for the next
    /// call.
    pub(crate) consumed: usize,
    /// The bytes the terminal wants written back to the PTY: its answers to
    /// what the program asked of it, such as the cursor's position.
    pub(crate) replies: Vec<u8>,
    /// The text the pane's program put on the clipboard (OSC 52), the newest
    /// if it set it more than once.
    pub(crate) clipboard: Option<String>,
    /// Title and text of each notification the pane's program finished (OSC 9,
    /// OSC 99 or OSC 777), oldest first. Either may be empty.
    pub(crate) notifications: Vec<(String, String)>,
    /// The name the pane's program set with `ESC k`, if it finished one; the
    /// latest wins.
    pub(crate) window_name: Option<String>,
    /// Whether bells rang.
    pub(crate) rang: bool,
    /// Whether a held update began: the view is a whole frame, and any
    /// update held before has ended.
    pub(crate) sync_began: bool,
}

/// A capture's text would pass the most bytes it may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OverLimit;

/// A terminal emulator holding one pane's screen.
pub(crate) trait Screen: Send {
    /// A blank screen of `size` keeping `history` lines, for a new program in
    /// the same pane. It takes nothing from this one but the shape of the
    /// cursor, not blinking.
    fn renewed(&self, size: Size, history: usize) -> Box<dyn Screen>;
    /// Sets the colours the program is told when it asks for its terminal's. A
    /// new screen knows none and gives no answer.
    fn set_host_colors(&mut self, colors: HostColors);
    /// Parses PTY output until the step that brings the cells written to
    /// `budget`; a budget of 0 acts as 1. A step is one escape sequence,
    /// or a run of up to 1 KiB of text and the C0 controls within it, and a
    /// reset is charged a screen.
    ///
    /// The caller passes `bytes[consumed..]`, followed by later output, to
    /// the next call. A stop inside a sequence or a character keeps the
    /// parser's place. `consumed` is 0 only when finishing a character held
    /// from the previous call spent the budget; the next call gets further.
    fn feed_within(&mut self, bytes: &[u8], budget: usize) -> Fed;
    /// Parses all of `bytes` at any cost, for input whose cost the caller
    /// bounds and for tests. Returns the replies alone of what
    /// [`Screen::feed_within`] does.
    fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.feed_within(bytes, usize::MAX).replies
    }
    /// Resizes the grid.
    fn resize(&mut self, size: Size);
    /// Current grid size.
    fn size(&self) -> Size;
    /// Copies out the visible screen, at the scroll offset.
    fn snapshot(&self) -> Snapshot;
    /// The cursor, as [`Screen::snapshot`] gives it, without copying the
    /// screen.
    fn cursor(&self) -> Cursor;
    /// The cells of row `row` of the live screen, whatever the scroll
    /// offset; while a synchronized update is open, of the screen as it was
    /// when the update began. A row past the bottom has none.
    fn live_row(&self, row: u16) -> &[Cell];
    /// The cursor on the screen [`Screen::live_row`] reads.
    fn live_cursor(&self) -> Cursor;
    /// Moves the view `lines` back into history; negative moves it towards
    /// live output. The view stops at the oldest line and at the live screen.
    fn scroll(&mut self, lines: i32);
    /// How far back the view is, and how many lines of history there are.
    fn scroll_position(&self) -> (usize, usize);
    /// Returns the view to live output.
    fn reset_scroll(&mut self);
    /// A frozen copy of the history and the live screen, for copy mode:
    /// the history is left out on the alternate screen, and a view held for
    /// a synchronized update is not used.
    fn freeze(&self) -> FrozenLines;
    /// Everything the program running in the pane asked of its terminal that
    /// changes what input must be sent.
    fn pane_modes(&self) -> PaneModes;
    /// The title the pane's program last set (OSC 0 or 2), at most
    /// `MAX_TITLE_BYTES` bytes; empty until it sets one.
    fn title(&self) -> &str;
    /// Whether the view is held back by a synchronized update that has not
    /// ended.
    fn sync_open(&self) -> bool;
    /// Ends a held update early, so the view shows what has arrived.
    fn release_sync(&mut self);
    /// The text of `lines`, one string per line, numbered from the oldest
    /// line of history: lines `0..h` are history, `h` being the second
    /// number of [`Screen::scroll_position`], and the screen's rows follow.
    /// It reads the live screen whatever the view shows. With `escapes`,
    /// colours and attributes are written as SGR sequences. A wide character
    /// in a one-column screen, which [`Screen::snapshot`] shows as `?`, is
    /// written as itself (X2).
    ///
    /// Each line counts its bytes and one for the newline it is printed
    /// with. Making lines stops at the first that takes the count past
    /// `max_bytes`, so no more than one line is made past the bound.
    ///
    /// # Errors
    ///
    /// [`OverLimit`] if the text passes `max_bytes`.
    fn capture(
        &self,
        lines: Range<usize>,
        escapes: bool,
        max_bytes: usize,
    ) -> Result<Vec<String>, OverLimit>;
}

/// The form a program asked its mouse reports to take.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum MouseEncoding {
    /// The X10 form: one byte for each coordinate, so nothing past 222.
    #[default]
    X10,
    /// The X10 form with the button and each coordinate as UTF-8 (1005), so
    /// nothing past 2014.
    Utf8,
    /// The SGR form (1006): decimal coordinates, and a release says which
    /// button.
    Sgr,
}

/// What the program in a pane asked of its terminal, apart from how it is
/// drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PaneModes {
    /// Modes that change the bytes keys send.
    pub(crate) term: TermModes,
    /// How much of the mouse it wants.
    pub(crate) mouse: MouseReport,
    /// The form it wants mouse reports in.
    pub(crate) mouse_encoding: MouseEncoding,
    /// Whether it wants to be told when the terminal gains or loses focus.
    pub(crate) focus_events: bool,
    /// Whether it is on the alternate screen.
    pub(crate) alt_screen: bool,
    /// Whether the wheel sends cursor keys on the alternate screen (1007).
    pub(crate) alternate_scroll: bool,
}

impl Default for PaneModes {
    fn default() -> PaneModes {
        PaneModes {
            term: TermModes::default(),
            mouse: MouseReport::Off,
            mouse_encoding: MouseEncoding::X10,
            focus_events: false,
            alt_screen: false,
            alternate_scroll: true,
        }
    }
}

/// Creates the default emulator.
pub(crate) fn new_screen(size: Size, history: usize) -> Box<dyn Screen> {
    Box::new(TermScreen::new(size, history))
}

#[cfg(test)]
mod tests;
