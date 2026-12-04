//! Modes that change how the emulator itself behaves: insert, origin and
//! wrap.

use vte::Params;

use crate::cursor;
use crate::terminal::Emulator;

/// Insert mode (IRM), set and reset with `CSI 4 h` and `CSI 4 l`.
const INSERT_MODE: u16 = 4;
/// Origin mode (DECOM), set and reset with `CSI ? 6 h` and `CSI ? 6 l`.
const ORIGIN_MODE: u16 = 6;
/// Auto-wrap mode (DECAWM), set and reset with `CSI ? 7 h` and `CSI ? 7 l`.
const WRAP_MODE: u16 = 7;

/// The DEC private modes the emulator acts on itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DecModes {
    /// Positions are relative to the scroll region, and the cursor stays
    /// inside it.
    pub(crate) origin: bool,
    /// Printing past the last column wraps to the next row. When off, the
    /// last column is overwritten instead.
    pub(crate) wrap: bool,
}

impl Default for DecModes {
    fn default() -> DecModes {
        DecModes {
            origin: false,
            wrap: true,
        }
    }
}

/// SM and RM: sets or resets each listed mode. Insert mode is the only one
/// that changes anything; line feed mode (20) leaves line feeds as they are.
pub(crate) fn set_ansi(emu: &mut Emulator, params: &Params, on: bool) {
    for mode in params.iter().filter_map(|p| p.first()) {
        if *mode == INSERT_MODE {
            emu.insert = on;
        }
    }
}

/// DECSET and DECRST: sets or resets each listed mode. Setting origin mode
/// homes the cursor, resetting it leaves the cursor where it is.
pub(crate) fn set_private(emu: &mut Emulator, params: &Params, on: bool) {
    for mode in params.iter().filter_map(|p| p.first()) {
        match *mode {
            ORIGIN_MODE => {
                emu.dec.origin = on;
                if on {
                    cursor::goto_origin(emu, 0, 0);
                }
            }
            WRAP_MODE => emu.dec.wrap = on,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
