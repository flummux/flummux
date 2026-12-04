//! Terminal emulation behind our own trait.
//!
//! Panes run on `flummux-term` through [`TermScreen`]; callers see only
//! protocol types, and no `flummux-term` type leaves this module.

#[cfg(test)]
mod golden;
mod term;

use flummux_protocol::{Cell, Cursor, MAX_ZEROWIDTH, Size, TermModes};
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

/// A terminal emulator holding one pane's screen.
pub(crate) trait Screen: Send {
    /// Parses PTY output. Returns bytes the terminal wants written back to the
    /// PTY (cursor-position and device-attribute replies).
    fn feed(&mut self, bytes: &[u8]) -> Vec<u8>;
    /// Resizes the grid.
    fn resize(&mut self, size: Size);
    /// Current grid size.
    fn size(&self) -> Size;
    /// Copies out the visible screen, at the scroll offset.
    fn snapshot(&self) -> Snapshot;
    /// Moves the view `lines` back into history; negative moves it towards
    /// live output. The view stops at the oldest line and at the live screen.
    fn scroll(&mut self, lines: i32);
    /// How far back the view is, and how many lines of history there are.
    fn scroll_position(&self) -> (usize, usize);
    /// Returns the view to live output.
    fn reset_scroll(&mut self);
    /// Everything the program running in the pane asked of its terminal that
    /// changes what input must be sent.
    fn pane_modes(&self) -> PaneModes;
    /// Whether the view is held back by a synchronized update that has not
    /// ended.
    fn sync_open(&self) -> bool;
    /// Ends a held update early, so the view shows what has arrived.
    fn release_sync(&mut self);
    /// How many held updates have begun, wrapping. A change across a feed
    /// means one began in it: the view is a whole frame, and any update
    /// held before has ended.
    fn sync_epoch(&self) -> u64;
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
pub(crate) fn new_screen(size: Size, history: usize) -> Box<dyn Screen> {
    Box::new(TermScreen::new(size, history))
}

/// The cells of `text` laid out on one row of `cols` columns, as a terminal
/// would draw it: wide characters take a `Wide` cell and its spacer,
/// combining marks stay on their cell, and text past the row is cut. A wide
/// character that would straddle the end of the row is left out. Control
/// characters become spaces, so the text can never act as an escape sequence.
pub(crate) fn line_cells(text: &str, cols: u16) -> Vec<Cell> {
    if cols == 0 {
        return Vec::new();
    }
    let mut screen = TermScreen::new(Size::new(cols, 1), 0);
    screen.feed(row_text(text, cols).as_bytes());
    screen.snapshot().cells
}

/// The start of `text` that a row of `cols` cells can show, with control
/// characters made spaces. It is never longer than the row's cells and
/// their combining marks, however many zero-width characters `text` holds.
fn row_text(text: &str, cols: u16) -> String {
    let mut used = 0;
    text.chars()
        .take(usize::from(cols) * (1 + MAX_ZEROWIDTH))
        .map(|c| if c.is_control() { ' ' } else { c })
        .take_while(|&c| {
            used += flummux_term::char_width(c);
            used <= usize::from(cols)
        })
        .collect()
}

#[cfg(test)]
mod tests;
