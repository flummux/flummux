//! Setting, resetting and asking about modes: the ANSI ones (SM, RM) and the
//! DEC private ones (DECSET, DECRST), and DECRQM's answers about both.
//!
//! The modes a program must be told its input depends on live in
//! [`Modes`](crate::Modes). The rest are here, whether or not they change
//! anything the emulator does, because a program can ask after any of them.

use vte::Params;

use crate::alt::{self, Switch};
use crate::reply;
use crate::terminal::{Emulator, MouseMode};
use crate::{cursor, edit};

/// Insert mode (IRM).
const INSERT: u16 = 4;
/// Line feed/new line mode (LNM).
const LINE_FEED_NEW_LINE: u16 = 20;

/// Cursor keys send application sequences (DECCKM).
const APP_CURSOR: u16 = 1;
/// Column mode (DECCOLM).
const COLUMN: u16 = 3;
/// Origin mode (DECOM).
const ORIGIN: u16 = 6;
/// Auto-wrap mode (DECAWM).
const WRAP: u16 = 7;
/// The cursor blinks.
const BLINK: u16 = 12;
/// The cursor is shown (DECTCEM).
const SHOW_CURSOR: u16 = 25;
/// The alternate screen, without saving the cursor.
const ALT_SCREEN: u16 = 47;
/// Presses, releases and the wheel are reported.
const MOUSE_CLICK: u16 = 1000;
/// Movement while a button is held is reported too.
const MOUSE_DRAG: u16 = 1002;
/// All movement is reported.
const MOUSE_MOTION: u16 = 1003;
/// Focus changes are reported.
const FOCUS_EVENTS: u16 = 1004;
/// Mouse reports use UTF-8 coordinates.
const UTF8_MOUSE: u16 = 1005;
/// Mouse reports use the SGR form.
const SGR_MOUSE: u16 = 1006;
/// The wheel sends cursor keys on the alternate screen.
const ALTERNATE_SCROLL: u16 = 1007;
/// The alternate screen, cleared when left.
const ALT_SCREEN_CLEARING: u16 = 1047;
/// Bells ask for attention.
const URGENCY_HINTS: u16 = 1042;
/// The alternate screen, with the cursor saved and the screen cleared.
const ALT_SCREEN_SAVING: u16 = 1049;
/// Pastes are bracketed.
const BRACKETED_PASTE: u16 = 2004;
/// Updates are synchronized.
const SYNCHRONIZED: u16 = 2026;

/// The highest cursor style DECSCUSR knows.
const MAX_CURSOR_STYLE: u16 = 6;

/// What DECRQM says about a mode.
#[derive(Debug, Clone, Copy)]
enum State {
    /// The terminal does not know the mode.
    Unsupported = 0,
    /// The mode is set.
    Set = 1,
    /// The mode is reset.
    Reset = 2,
}

impl From<bool> for State {
    fn from(set: bool) -> State {
        if set { State::Set } else { State::Reset }
    }
}

/// The modes the emulator keeps itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is a separate mode the program sets or resets on its own"
)]
pub(crate) struct DecModes {
    /// Positions are relative to the scroll region, and the cursor stays
    /// inside it.
    pub(crate) origin: bool,
    /// Printing past the last column wraps to the next row. When off, the
    /// last column is overwritten instead.
    pub(crate) wrap: bool,
    /// Mouse reports use UTF-8 coordinates. Setting it clears the SGR form
    /// and the other way round.
    utf8_mouse: bool,
    /// The wheel sends cursor keys on the alternate screen.
    alternate_scroll: bool,
    /// Bells ask for attention.
    urgency_hints: bool,
    /// The cursor blinks.
    blinking: bool,
    /// Line feeds also return the carriage. Nothing acts on it.
    line_feed_new_line: bool,
    /// An update is being drawn that is not to be shown until it is done.
    pub(crate) synchronized: bool,
}

impl Default for DecModes {
    fn default() -> DecModes {
        DecModes {
            origin: false,
            wrap: true,
            utf8_mouse: false,
            alternate_scroll: true,
            urgency_hints: true,
            blinking: false,
            line_feed_new_line: false,
            synchronized: false,
        }
    }
}

/// SM and RM: sets or resets each listed mode. Insert mode is the only one
/// that changes anything; line feed mode (20) leaves line feeds as they are.
pub(crate) fn set_ansi(emu: &mut Emulator, params: &Params, on: bool) {
    for mode in params.iter().filter_map(|p| p.first()) {
        match *mode {
            INSERT => emu.insert = on,
            LINE_FEED_NEW_LINE => emu.dec.line_feed_new_line = on,
            _ => {}
        }
    }
}

/// DECSET and DECRST: sets or resets each listed mode. Setting or resetting
/// origin mode homes the cursor, and column mode clears the screen.
pub(crate) fn set_private(emu: &mut Emulator, params: &Params, on: bool) {
    for mode in params.iter().filter_map(|p| p.first()) {
        private(emu, *mode, on);
    }
}

fn private(emu: &mut Emulator, mode: u16, on: bool) {
    match mode {
        APP_CURSOR => emu.modes.app_cursor = on,
        COLUMN => edit::column_mode(emu),
        ORIGIN => {
            emu.dec.origin = on;
            cursor::goto_origin(emu, 0, 0);
        }
        WRAP => emu.dec.wrap = on,
        BLINK => emu.dec.blinking = on,
        SHOW_CURSOR => emu.show_cursor = on,
        ALT_SCREEN => switch_screen(emu, on, Switch::Plain),
        ALT_SCREEN_CLEARING => switch_screen(emu, on, Switch::ClearOnLeave),
        ALT_SCREEN_SAVING => switch_screen(emu, on, Switch::SaveCursor),
        MOUSE_CLICK => mouse(emu, MouseMode::Click, on),
        MOUSE_DRAG => mouse(emu, MouseMode::Drag, on),
        MOUSE_MOTION => mouse(emu, MouseMode::Motion, on),
        FOCUS_EVENTS => emu.modes.focus_events = on,
        UTF8_MOUSE => {
            emu.dec.utf8_mouse = on;
            emu.modes.sgr_mouse &= !on;
        }
        SGR_MOUSE => {
            emu.modes.sgr_mouse = on;
            emu.dec.utf8_mouse &= !on;
        }
        ALTERNATE_SCROLL => emu.dec.alternate_scroll = on,
        URGENCY_HINTS => emu.dec.urgency_hints = on,
        BRACKETED_PASTE => emu.modes.bracketed_paste = on,
        SYNCHRONIZED => emu.dec.synchronized = on,
        _ => {}
    }
}

/// Enters or leaves the alternate screen.
fn switch_screen(emu: &mut Emulator, on: bool, switch: Switch) {
    if on {
        alt::enter(emu, switch);
    } else {
        alt::leave(emu, switch);
    }
}

/// Setting a mouse mode replaces the one before. Resetting one that is not
/// the current mode changes nothing.
fn mouse(emu: &mut Emulator, mode: MouseMode, on: bool) {
    if on {
        emu.modes.mouse = mode;
    } else if emu.modes.mouse == mode {
        emu.modes.mouse = MouseMode::Off;
    }
}

/// DECSCUSR: an odd style makes the cursor blink and an even one steady,
/// and 0 returns to steady. The shape is not kept.
pub(crate) fn cursor_style(emu: &mut Emulator, style: u16) {
    if style <= MAX_CURSOR_STYLE {
        emu.dec.blinking = style % 2 == 1;
    }
}

/// DECRQM for an ANSI mode: `CSI mode ; state $ y`.
pub(crate) fn report_ansi(emu: &mut Emulator, mode: u16) {
    let state = match mode {
        INSERT => emu.insert.into(),
        LINE_FEED_NEW_LINE => emu.dec.line_feed_new_line.into(),
        _ => State::Unsupported,
    };
    reply::send(emu, &format!("\x1b[{mode};{}$y", state as u8));
}

/// DECRQM for a private mode: `CSI ? mode ; state $ y`.
pub(crate) fn report_private(emu: &mut Emulator, mode: u16) {
    let state = private_state(emu, mode);
    reply::send(emu, &format!("\x1b[?{mode};{}$y", state as u8));
}

fn private_state(emu: &Emulator, mode: u16) -> State {
    let modes = &emu.modes;
    match mode {
        APP_CURSOR => modes.app_cursor.into(),
        ORIGIN => emu.dec.origin.into(),
        WRAP => emu.dec.wrap.into(),
        BLINK => emu.dec.blinking.into(),
        SHOW_CURSOR => emu.show_cursor.into(),
        ALT_SCREEN | ALT_SCREEN_CLEARING | ALT_SCREEN_SAVING => modes.alt_screen.into(),
        MOUSE_CLICK => (modes.mouse == MouseMode::Click).into(),
        MOUSE_DRAG => (modes.mouse == MouseMode::Drag).into(),
        MOUSE_MOTION => (modes.mouse == MouseMode::Motion).into(),
        FOCUS_EVENTS => modes.focus_events.into(),
        UTF8_MOUSE => emu.dec.utf8_mouse.into(),
        SGR_MOUSE => modes.sgr_mouse.into(),
        ALTERNATE_SCROLL => emu.dec.alternate_scroll.into(),
        URGENCY_HINTS => emu.dec.urgency_hints.into(),
        BRACKETED_PASTE => modes.bracketed_paste.into(),
        SYNCHRONIZED => emu.dec.synchronized.into(),
        _ => State::Unsupported,
    }
}

#[cfg(test)]
mod tests;
