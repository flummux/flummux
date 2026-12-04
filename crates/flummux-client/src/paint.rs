//! Turns server frames into escape sequences for the host terminal.

use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::queue;
use crossterm::style::{Attribute, Print, SetAttribute};
use crossterm::terminal::{Clear, ClearType};
use flummux_protocol::{Attrs, Cell, CellRun, CellWidth, Color, FrameUpdate, TermModes};
use std::io::{self, Write};

/// Attribute flags paired with the SGR parameter that turns each one on.
const SGR_ATTRIBUTES: [(Attrs, u8); 8] = [
    (Attrs::BOLD, 1),
    (Attrs::DIM, 2),
    (Attrs::ITALIC, 3),
    (Attrs::UNDERLINE, 4),
    (Attrs::BLINK, 5),
    (Attrs::REVERSE, 7),
    (Attrs::HIDDEN, 8),
    (Attrs::STRIKE, 9),
];

/// The visual style of a cell, compared to avoid redundant escape sequences.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Style {
    fg: Color,
    bg: Color,
    attrs: Attrs,
}

impl Style {
    const PLAIN: Style = Style {
        fg: Color::Default,
        bg: Color::Default,
        attrs: Attrs::EMPTY,
    };

    fn of(cell: &Cell) -> Style {
        Style {
            fg: cell.fg,
            bg: cell.bg,
            attrs: cell.attrs,
        }
    }
}

/// Writes a colour as raw SGR; `layer` is 38 for foreground, 48 for
/// background. Written by hand rather than with crossterm's colour commands
/// because those silently emit nothing when the host sets `NO_COLOR`, and a
/// multiplexer must relay its children's colours regardless. Default needs no
/// sequence: callers reset first.
fn write_color<W: Write>(out: &mut W, layer: u8, color: Color) -> io::Result<()> {
    match color {
        Color::Default => Ok(()),
        Color::Indexed(i) => write!(out, "\x1b[{layer};5;{i}m"),
        Color::Rgb(r, g, b) => write!(out, "\x1b[{layer};2;{r};{g};{b}m"),
    }
}

/// Moves from the terminal's plain state to `style`. Callers reset first:
/// a full reset is the one sequence that reliably clears every attribute.
fn queue_style<W: Write>(out: &mut W, style: Style) -> io::Result<()> {
    write_color(out, 38, style.fg)?;
    write_color(out, 48, style.bg)?;
    for (flag, code) in SGR_ATTRIBUTES {
        if style.attrs.contains(flag) {
            write!(out, "\x1b[{code}m")?;
        }
    }
    Ok(())
}

fn queue_run<W: Write>(out: &mut W, run: &CellRun) -> io::Result<()> {
    queue!(
        out,
        SetAttribute(Attribute::Reset),
        MoveTo(run.col, run.row)
    )?;
    let mut current = Style::PLAIN;
    for cell in &run.cells {
        // The server never splits a wide character across runs, so skipping
        // the spacer cannot leave the cursor misplaced.
        if cell.width == CellWidth::WideSpacer {
            continue;
        }
        let style = Style::of(cell);
        if style != current {
            queue!(out, SetAttribute(Attribute::Reset))?;
            queue_style(out, style)?;
            current = style;
        }
        queue!(out, Print(cell.ch))?;
        for &mark in &cell.zerowidth {
            queue!(out, Print(mark))?;
        }
    }
    queue!(out, SetAttribute(Attribute::Reset))
}

/// Button-event tracking with SGR coordinates.
const MOUSE_ON: &str = "\x1b[?1000h\x1b[?1002h\x1b[?1006h";
/// Undoes [`MOUSE_ON`], in the reverse order.
const MOUSE_OFF: &str = "\x1b[?1006l\x1b[?1002l\x1b[?1000l";
/// Focus in and out reporting.
const FOCUS_ON: &str = "\x1b[?1004h";
/// Undoes [`FOCUS_ON`].
const FOCUS_OFF: &str = "\x1b[?1004l";

/// Starts a synchronized update: the host holds its display until [`END_SYNC`].
const BEGIN_SYNC: &str = "\x1b[?2026h";
/// Ends a synchronized update. Hosts without the mode ignore both sequences.
const END_SYNC: &str = "\x1b[?2026l";

/// Queues the sequence for one mode, `on` or off.
fn queue_mode<W: Write>(out: &mut W, on: bool, enable: &str, disable: &str) -> io::Result<()> {
    queue!(out, Print(if on { enable } else { disable }))
}

/// Paints frames and remembers which terminal modes are currently on, so each
/// mode is only toggled when the server's state changes.
#[derive(Debug, Default)]
pub(crate) struct Painter {
    modes: TermModes,
    /// Whether the host terminal is reporting the mouse.
    mouse: bool,
    /// Whether the host terminal is reporting its focus.
    focus_events: bool,
}

impl Painter {
    /// A painter that assumes the host terminal has every mode off.
    pub(crate) fn new() -> Painter {
        Painter::default()
    }

    /// Draws `frame` into `out` as one synchronized update and flushes once.
    pub(crate) fn paint<W: Write>(&mut self, out: &mut W, frame: &FrameUpdate) -> io::Result<()> {
        queue!(out, Print(BEGIN_SYNC))?;
        let drawn = self.queue_frame(out, frame);
        // Queued even when drawing failed: an unterminated update freezes the
        // host terminal's view.
        queue!(out, Print(END_SYNC))?;
        drawn?;
        out.flush()
    }

    fn queue_frame<W: Write>(&mut self, out: &mut W, frame: &FrameUpdate) -> io::Result<()> {
        // Hidden while drawing so the cursor does not flicker across the screen.
        queue!(out, Hide)?;
        if frame.full {
            queue!(out, Clear(ClearType::All))?;
        }
        for run in &frame.runs {
            queue_run(out, run)?;
        }
        self.queue_modes(out, frame.modes)?;
        queue!(out, MoveTo(frame.cursor.col, frame.cursor.row))?;
        if frame.cursor.visible {
            queue!(out, Show)?;
        }
        Ok(())
    }

    /// Turns every mirrored mode off, and ends any synchronized update a
    /// paint cut short left open; used when the client exits.
    pub(crate) fn reset_modes<W: Write>(&mut self, out: &mut W) -> io::Result<()> {
        // Unconditional: on exit the terminal must be clean even if our
        // mirror of its state has drifted.
        self.modes = TermModes::default();
        queue!(out, Print(END_SYNC))?;
        queue_mode(out, false, "\x1b[?1h", "\x1b[?1l")?;
        queue_mode(out, false, "\x1b=", "\x1b>")?;
        queue_mode(out, false, "\x1b[?2004h", "\x1b[?2004l")?;
        self.mouse = false;
        queue_mode(out, false, MOUSE_ON, MOUSE_OFF)?;
        self.focus_events = false;
        queue_mode(out, false, FOCUS_ON, FOCUS_OFF)?;
        out.flush()
    }

    /// Applies the modes the server wants the host terminal to report,
    /// toggling only what changed.
    pub(crate) fn set_host_modes<W: Write>(
        &mut self,
        out: &mut W,
        mouse: bool,
        focus_events: bool,
    ) -> io::Result<()> {
        if mouse != self.mouse {
            self.mouse = mouse;
            queue_mode(out, mouse, MOUSE_ON, MOUSE_OFF)?;
        }
        if focus_events != self.focus_events {
            self.focus_events = focus_events;
            queue_mode(out, focus_events, FOCUS_ON, FOCUS_OFF)?;
        }
        out.flush()
    }

    fn queue_modes<W: Write>(&mut self, out: &mut W, new: TermModes) -> io::Result<()> {
        let old = self.modes;
        if new.app_cursor != old.app_cursor {
            queue_mode(out, new.app_cursor, "\x1b[?1h", "\x1b[?1l")?;
        }
        if new.app_keypad != old.app_keypad {
            queue_mode(out, new.app_keypad, "\x1b=", "\x1b>")?;
        }
        if new.bracketed_paste != old.bracketed_paste {
            queue_mode(out, new.bracketed_paste, "\x1b[?2004h", "\x1b[?2004l")?;
        }
        self.modes = new;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
