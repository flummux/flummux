//! Character sets: what a printed character becomes before it is drawn.
//!
//! Four slots (G0 to G3) each hold ASCII or the DEC special graphics set.
//! Only G0 and G1 can be shifted to, with SI and SO. A save keeps the slots
//! but not which one is shifted to.

use crate::terminal::Emulator;

/// SO, which shifts to G1.
const SHIFT_OUT: u8 = 0x0e;
/// SI, which shifts to G0.
const SHIFT_IN: u8 = 0x0f;

/// The slot SI shifts to.
const G0: usize = 0;
/// The slot SO shifts to.
const G1: usize = 1;

/// Intermediate bytes that designate slots G0 to G3, in order.
const SLOT_DESIGNATORS: &[u8; 4] = b"()*+";

/// The first character the graphics set changes.
const GRAPHICS_FIRST: u32 = 0x5f;

/// What the graphics set makes of `0x5f..=0x7e`, in order.
const GRAPHICS: [char; 32] = [
    ' ', '◆', '▒', '\u{2409}', '\u{240c}', '\u{240d}', '\u{240a}', '°', '±', '\u{2424}',
    '\u{240b}', '┘', '┐', '┌', '└', '┼', '⎺', '⎻', '─', '⎼', '⎽', '├', '┤', '┴', '┬', '│', '≤',
    '≥', 'π', '≠', '£', '·',
];

/// A character set.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Charset {
    /// Characters print as they are.
    #[default]
    Ascii,
    /// DEC special graphics: line drawing and a few symbols.
    Graphics,
}

impl Charset {
    /// The set an escape sequence's final byte names, if it is one of the two
    /// supported.
    fn from_final(byte: u8) -> Option<Charset> {
        match byte {
            b'B' => Some(Charset::Ascii),
            b'0' => Some(Charset::Graphics),
            _ => None,
        }
    }

    fn map(self, c: char) -> char {
        match self {
            Charset::Ascii => c,
            Charset::Graphics => u32::from(c)
                .checked_sub(GRAPHICS_FIRST)
                .and_then(|offset| GRAPHICS.get(usize::try_from(offset).ok()?))
                .copied()
                .unwrap_or(c),
        }
    }
}

/// ESC `(`, `)`, `*` or `+` followed by `0` or `B`: sets the slot the
/// intermediate names to the set the final byte names. Anything else is
/// ignored.
pub(crate) fn designate(emu: &mut Emulator, intermediate: u8, final_byte: u8) {
    let slot = SLOT_DESIGNATORS.iter().position(|&b| b == intermediate);
    if let (Some(slot), Some(set)) = (slot, Charset::from_final(final_byte)) {
        emu.charsets[slot] = set;
    }
}

/// SO and SI: shift to G1 and to G0. Any other control byte is ignored.
pub(crate) fn control(emu: &mut Emulator, byte: u8) {
    match byte {
        SHIFT_OUT => emu.shifted_to = G1,
        SHIFT_IN => emu.shifted_to = G0,
        _ => {}
    }
}

/// `c` as the shifted-to set draws it.
pub(crate) fn map(emu: &Emulator, c: char) -> char {
    emu.charsets[emu.shifted_to].map(c)
}

#[cfg(test)]
mod tests;
