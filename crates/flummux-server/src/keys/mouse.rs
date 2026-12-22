//! Mouse reports: decoding the SGR form a host terminal sends, and encoding
//! an event for a pane whose program asked for the mouse.

use super::Mods;
use super::decode::ESC;
use crate::screen::{MouseEncoding, MouseReport, PaneModes};

/// Added to every byte after `CSI M` in the X10 and UTF-8 forms so it is a
/// printable character.
const X10_OFFSET: u8 = 32;
/// The last code point the UTF-8 form (mode 1005) carries: two bytes.
const UTF8_MAX: u16 = 0x7FF;
/// Button bit: the pointer moved.
const MOTION: u16 = 32;
/// Button bit: a wheel turned.
const WHEEL: u16 = 64;
/// Button bit: one of buttons 8 to 11 (8 and 9 are thumb back and forward).
const EXTRA_BUTTON: u16 = 128;
/// The bits of a button code that name the button or the wheel's turn; the
/// others are the modifiers and motion.
const BUTTON_BITS: u16 = EXTRA_BUTTON | WHEEL | 3;
/// The low bits of a button code that name no button: a release in the X10
/// and UTF-8 forms, and motion with no button held.
const NO_BUTTON: u16 = 3;

/// A mouse button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Button {
    /// The left button.
    Left,
    /// The middle button.
    Middle,
    /// The right button.
    Right,
    /// The back thumb button (button 8).
    Back,
    /// The forward thumb button (button 9).
    Forward,
    /// Button 10.
    Tenth,
    /// Button 11.
    Eleventh,
}

impl Button {
    /// The button that `code`, the [`BUTTON_BITS`] of a report's button
    /// code, names.
    fn from_code(code: u16) -> Option<Button> {
        match code {
            0 => Some(Button::Left),
            1 => Some(Button::Middle),
            2 => Some(Button::Right),
            128 => Some(Button::Back),
            129 => Some(Button::Forward),
            130 => Some(Button::Tenth),
            131 => Some(Button::Eleventh),
            _ => None,
        }
    }

    /// The [`BUTTON_BITS`] of a report's button code that name this button.
    fn code(self) -> u16 {
        match self {
            Button::Left => 0,
            Button::Middle => 1,
            Button::Right => 2,
            Button::Back => 128,
            Button::Forward => 129,
            Button::Tenth => 130,
            Button::Eleventh => 131,
        }
    }
}

/// What the mouse did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MouseKind {
    /// A button went down.
    Press(Button),
    /// A button came up.
    Release(Button),
    /// The pointer moved with a button held.
    Drag(Button),
    /// The pointer moved with no button held.
    Move,
    /// The wheel turned away from the user.
    WheelUp,
    /// The wheel turned towards the user.
    WheelDown,
    /// The wheel turned, or tilted, to the left (button 6).
    WheelLeft,
    /// The wheel turned, or tilted, to the right (button 7).
    WheelRight,
}

impl MouseKind {
    /// Whether this starts an act of its own, like a key: a button press or
    /// a wheel turn (a press of buttons 4 to 7 in the X protocol). The
    /// others carry on a gesture or only move the pointer.
    pub(super) fn is_press(self) -> bool {
        matches!(
            self,
            Self::Press(_) | Self::WheelUp | Self::WheelDown | Self::WheelLeft | Self::WheelRight
        )
    }

    /// Whether this is a press that tmux binds to nothing by default: a
    /// sideways turn of the wheel, or a press of one of buttons 8 to 11.
    pub(super) fn is_unbound_press(self) -> bool {
        matches!(
            self,
            Self::WheelLeft
                | Self::WheelRight
                | Self::Press(Button::Back | Button::Forward | Button::Tenth | Button::Eleventh)
        )
    }
}

/// A mouse event at a cell of the client's screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MouseEvent {
    /// What happened.
    pub(crate) kind: MouseKind,
    /// Zero-based column on the client's screen.
    pub(crate) col: u16,
    /// Zero-based row on the client's screen.
    pub(crate) row: u16,
    /// The modifiers held.
    pub(crate) mods: Mods,
}

/// The event an SGR report (`ESC [ < button ; column ; row` and `M` or `m`)
/// stands for, given its parameter bytes after `ESC [` and its final byte.
/// Motion with no button held comes in the press form. `None` for anything
/// else, and for a release of the wheel or of no button, which nothing here
/// acts on.
pub(super) fn decode_sgr(params: &[u8], final_byte: u8) -> Option<MouseEvent> {
    let release = match final_byte {
        b'M' => false,
        b'm' => true,
        _ => return None,
    };
    let text = std::str::from_utf8(params.strip_prefix(b"<")?).ok()?;
    let mut fields = text.split(';').map(|field| field.parse::<u16>().ok());
    let (code, col, row) = (fields.next()??, fields.next()??, fields.next()??);
    if fields.next().is_some() {
        return None;
    }
    let mods = Mods {
        shift: code & 4 != 0,
        meta: code & 8 != 0,
        ctrl: code & 16 != 0,
    };
    let button = code & BUTTON_BITS;
    let kind = if button & WHEEL != 0 {
        match (button - WHEEL, release) {
            (0, false) => MouseKind::WheelUp,
            (1, false) => MouseKind::WheelDown,
            (2, false) => MouseKind::WheelLeft,
            (3, false) => MouseKind::WheelRight,
            _ => return None,
        }
    } else if let Some(button) = Button::from_code(button) {
        match (release, code & MOTION != 0) {
            (true, _) => MouseKind::Release(button),
            (false, true) => MouseKind::Drag(button),
            (false, false) => MouseKind::Press(button),
        }
    } else if code & MOTION != 0 && !release {
        MouseKind::Move
    } else {
        return None;
    };
    Some(MouseEvent {
        kind,
        col: col.checked_sub(1)?,
        row: row.checked_sub(1)?,
        mods,
    })
}

/// The bits a report's button code carries for the modifiers held.
fn modifier_bits(mods: Mods) -> u16 {
    u16::from(mods.shift) * 4 + u16::from(mods.meta) * 8 + u16::from(mods.ctrl) * 16
}

/// The button code a report carries for `event`, without the release marker
/// SGR leaves to its final byte.
fn button_code(event: &MouseEvent) -> u16 {
    let base = match event.kind {
        MouseKind::Press(button) | MouseKind::Release(button) => button.code(),
        MouseKind::Drag(button) => MOTION + button.code(),
        MouseKind::Move => MOTION + NO_BUTTON,
        MouseKind::WheelUp => WHEEL,
        MouseKind::WheelDown => WHEEL + 1,
        MouseKind::WheelLeft => WHEEL + 2,
        MouseKind::WheelRight => WHEEL + 3,
    };
    base + modifier_bits(event.mods)
}

/// Whether a program reporting at level `report` wants `kind`.
fn wanted(report: MouseReport, kind: MouseKind) -> bool {
    match report {
        MouseReport::Off => false,
        MouseReport::Click => !matches!(kind, MouseKind::Drag(_) | MouseKind::Move),
        MouseReport::Drag => kind != MouseKind::Move,
        MouseReport::Motion => true,
    }
}

/// The bytes that tell a pane's program about `event`, which happened at `at`
/// (zero-based column and row inside the pane), or `None` when the program
/// did not ask for it or the encoding cannot carry it. The report is in the
/// SGR form, the X10 form with the button and the coordinates as UTF-8 (mode
/// 1005), or the plain X10 form, by what the program asked for.
pub(crate) fn encode_mouse(
    event: &MouseEvent,
    at: (u16, u16),
    modes: PaneModes,
) -> Option<Vec<u8>> {
    if !wanted(modes.mouse, event.kind) {
        return None;
    }
    let (col, row) = at;
    let code = button_code(event);
    let utf8 = match modes.mouse_encoding {
        MouseEncoding::Sgr => {
            let last = if matches!(event.kind, MouseKind::Release(_)) {
                'm'
            } else {
                'M'
            };
            return Some(format!("\x1b[<{code};{};{}{last}", col + 1, row + 1).into_bytes());
        }
        MouseEncoding::Utf8 => true,
        MouseEncoding::X10 => false,
    };
    let code = if matches!(event.kind, MouseKind::Release(_)) {
        NO_BUTTON + modifier_bits(event.mods)
    } else {
        code
    };
    let mut bytes = vec![ESC, b'[', b'M'];
    push_value(&mut bytes, code, utf8)?;
    push_value(&mut bytes, col + 1, utf8)?;
    push_value(&mut bytes, row + 1, utf8)?;
    Some(bytes)
}

/// Appends `value`, a button code or a 1-based coordinate, plus 32, as one
/// byte (X10, so nothing past 223) or as the UTF-8 of that code point (mode
/// 1005, so nothing past 2015). `None` when it does not fit.
fn push_value(bytes: &mut Vec<u8>, value: u16, utf8: bool) -> Option<()> {
    let shifted = value.checked_add(u16::from(X10_OFFSET))?;
    if utf8 {
        if shifted > UTF8_MAX {
            return None;
        }
        let ch = char::from_u32(u32::from(shifted))?;
        bytes.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
    } else {
        bytes.push(u8::try_from(shifted).ok()?);
    }
    Some(())
}
