//! Terminal emulation behind our own trait.
//!
//! Panes run on `flummux-term` through [`TermScreen`]; callers see only
//! protocol types, and no `flummux-term` type leaves this module.

mod frozen;
#[cfg(test)]
mod golden;
mod term;

use std::ops::Range;

use flummux_protocol::{Cell, Cursor, MAX_COLS, MAX_ZEROWIDTH, Size, TermModes};

use crate::model::is_hidden;
pub(crate) use frozen::FrozenLines;
#[cfg(test)]
pub(crate) use frozen::frozen_lines;
#[cfg(test)]
pub(crate) use term::MAX_TITLE_BYTES;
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

/// How many cells one turn of a pane's output may write. A turn stops after
/// the step that spends it.
pub(crate) const FEED_BUDGET: usize = 65_536;

/// What one [`Screen::feed_within`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Fed {
    /// How many bytes of the input were taken. The rest is for the next
    /// call.
    pub(crate) consumed: usize,
    /// The bytes the terminal wants written back to the PTY (cursor-position
    /// and device-attribute replies).
    pub(crate) replies: Vec<u8>,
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
    /// bounds ([`line_cells`]) and for tests. Returns the replies, as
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
    /// The text the pane's program put on the clipboard (OSC 52) since the
    /// last take, the newest if it set it more than once.
    fn take_clipboard(&mut self) -> Option<String>;
    /// The name the pane's program set with `ESC k` since the last call, if
    /// it finished one; the latest wins.
    fn take_window_name(&mut self) -> Option<String>;
    /// Whether the view is held back by a synchronized update that has not
    /// ended.
    fn sync_open(&self) -> bool;
    /// Ends a held update early, so the view shows what has arrived.
    fn release_sync(&mut self);
    /// How many held updates have begun, wrapping. A change across a feed
    /// means one began in it: the view is a whole frame, and any update
    /// held before has ended.
    fn sync_epoch(&self) -> u64;
    /// How many bells the pane's program rang, wrapping. A change across a
    /// feed means bells rang in it.
    fn bells(&self) -> u64;
    /// The text of `lines`, one string per line, numbered from the oldest
    /// line of history: lines `0..h` are history, `h` being the second
    /// number of [`Screen::scroll_position`], and the screen's rows follow.
    /// It reads the live screen whatever the view shows. With `escapes`,
    /// colours and attributes are written as SGR sequences.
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

/// The cells of `text` laid out on one row of `cols` columns, as a terminal
/// would draw it: wide characters take a `Wide` cell and its spacer,
/// combining marks stay on their cell, and text past the row is cut. A wide
/// character that would straddle the end of the row is left out. Control
/// characters become spaces, so the text can never act as an escape sequence.
/// A row wider than a terminal can be ([`MAX_COLS`]) is laid out a
/// terminal's width at a time.
pub(crate) fn line_cells(text: &str, cols: u16) -> Vec<Cell> {
    let mut cells = Vec::with_capacity(usize::from(cols));
    let mut rest = text;
    let mut left = cols;
    while left > MAX_COLS {
        let (head, tail) = rest.split_at(fitting_prefix(rest, MAX_COLS));
        let width = u16::try_from(text_width(head)).unwrap_or(0);
        if width == 0 {
            break;
        }
        cells.extend(
            terminal_row(head, MAX_COLS)
                .into_iter()
                .take(usize::from(width)),
        );
        left -= width;
        rest = tail;
    }
    cells.extend(terminal_row(rest, left.min(MAX_COLS)));
    cells.resize(usize::from(cols), Cell::blank());
    cells
}

/// [`line_cells`] for a row no wider than a terminal can be.
fn terminal_row(text: &str, cols: u16) -> Vec<Cell> {
    if cols == 0 {
        return Vec::new();
    }
    let mut screen = TermScreen::new(Size::new(cols, 1), 0);
    screen.feed(row_text(text, cols).as_bytes());
    screen.snapshot().cells
}

/// The byte length of the longest start of `text` that fits in `cols`
/// columns, with the combining marks of its last character.
fn fitting_prefix(text: &str, cols: u16) -> usize {
    let mut used = 0;
    text.char_indices()
        .find(|&(_, c)| {
            used += cell_width(c);
            used > usize::from(cols)
        })
        .map_or(text.len(), |(at, _)| at)
}

/// The columns `c` takes in a row of text: a hidden character shows as a
/// space or U+FFFD (see [`shown_char`]), so it takes one.
fn cell_width(c: char) -> usize {
    if is_hidden(c) {
        1
    } else {
        flummux_term::char_width(c)
    }
}

/// The byte length of the characters that start `text` and take no column:
/// the combining marks a terminal attaches to the cell before them.
pub(crate) fn leading_marks(text: &str) -> usize {
    text.char_indices()
        .find(|&(_, c)| cell_width(c) != 0)
        .map_or(text.len(), |(at, _)| at)
}

/// Attaches each character of `marks` to `cell`, while it holds fewer than
/// [`MAX_ZEROWIDTH`].
pub(crate) fn attach_marks(cell: &mut Cell, marks: &str) {
    for mark in marks.chars() {
        if cell.zerowidth.len() >= MAX_ZEROWIDTH {
            break;
        }
        cell.zerowidth.push(mark);
    }
}

/// The columns [`line_cells`] would use for `text` on an unbounded row. A
/// control character counts 1, as it shows as a space.
pub(crate) fn text_width(text: &str) -> usize {
    text.chars().map(cell_width).sum()
}

/// A line of [`wrap`] being built.
#[derive(Default)]
struct Line {
    /// The text so far.
    text: String,
    /// The columns it takes.
    width: usize,
    /// The byte offset of its last space, if any.
    last_space: Option<usize>,
}

impl Line {
    /// Adds `c`, which takes `width` columns.
    fn push(&mut self, c: char, width: usize) {
        if c == ' ' {
            self.last_space = Some(self.text.len());
        }
        self.text.push(c);
        self.width += width;
    }

    /// Ends the line, at its last space when it has one (the space is
    /// dropped and the text after it stays as the start of the next line),
    /// else where it is. Returns the finished line.
    fn break_line(&mut self) -> String {
        let Some(at) = self.last_space.filter(|&at| at > 0) else {
            self.width = 0;
            return std::mem::take(&mut self.text);
        };
        let mut rest = Line::default();
        for c in self.text[at + 1..].chars() {
            rest.push(c, cell_width(c));
        }
        self.text.truncate(at);
        std::mem::replace(self, rest).text
    }

    /// Ends the line where it is, but for the spaces it ends with, which
    /// stay as the start of the next line; a line of nothing but spaces
    /// ends whole. Returns the finished line.
    fn break_before_spaces(&mut self) -> String {
        let kept = self.text.trim_end_matches(' ').len();
        if kept == 0 {
            return std::mem::take(self).text;
        }
        let spaces = self.text.split_off(kept);
        let rest = Line {
            width: spaces.len(),
            text: spaces,
            last_space: None,
        };
        std::mem::replace(self, rest).text
    }
}

/// How [`wrap`] breaks a line too long for its columns.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Wrap {
    /// At the line's last space that keeps it within the columns, and that
    /// space is dropped; a word longer than a line is broken where it
    /// reaches the edge. For prose, where a break reads as a space.
    #[default]
    Words,
    /// Where it reaches the edge, words or not, and no character is
    /// dropped. The spaces at a break start the next row, so they show as
    /// an indent: a row ends in a space only when it is all spaces. For
    /// text whose every character counts, where a reader must tell
    /// `/ tmp` from `/tmp` across a break.
    Width,
}

/// Breaks `text` into lines of at most `cols` columns, as `how` says. Each
/// `\n` starts a line. A wide character is never split, and one wider than
/// `cols` becomes U+FFFD. With no columns there are no lines. An empty
/// paragraph is an empty line.
pub(crate) fn wrap(text: &str, cols: u16, how: Wrap) -> Vec<String> {
    let cols = usize::from(cols);
    let mut lines = Vec::new();
    if cols == 0 {
        return lines;
    }
    for paragraph in text.split('\n') {
        let mut line = Line::default();
        for c in paragraph.chars() {
            let (c, width) = match cell_width(c) {
                w if w > cols => ('\u{FFFD}', 1),
                w => (c, w),
            };
            if how == Wrap::Words && c == ' ' && line.width + width > cols {
                lines.push(std::mem::take(&mut line).text);
                continue;
            }
            while line.width + width > cols {
                lines.push(match how {
                    Wrap::Words => line.break_line(),
                    Wrap::Width => line.break_before_spaces(),
                });
            }
            line.push(c, width);
        }
        lines.push(line.text);
    }
    lines
}

/// What a row of text shows for `c`: a control character, which a terminal
/// would act on, as a space; a bidi formatting or zero-width character,
/// which can make one text look like another, as U+FFFD, as a floating box
/// marks it; anything else as itself.
fn shown_char(c: char) -> char {
    if c.is_control() {
        ' '
    } else if is_hidden(c) {
        '\u{FFFD}'
    } else {
        c
    }
}

/// The start of `text` that a row of `cols` cells can show, with hidden
/// characters replaced as [`shown_char`] does. It is never longer than the
/// row's cells and their combining marks, however many zero-width
/// characters `text` holds.
fn row_text(text: &str, cols: u16) -> String {
    let mut used = 0;
    text.chars()
        .take(usize::from(cols) * (1 + MAX_ZEROWIDTH))
        .take_while(|&c| {
            used += cell_width(c);
            used <= usize::from(cols)
        })
        .map(shown_char)
        .collect()
}

#[cfg(test)]
mod tests;
