//! Bracketed pastes. While the active pane asks for it, the host terminal
//! wraps each paste in [`PASTE_START`] and [`PASTE_END`], and everything
//! between them reaches the pane whole, never read as keys. A paste that goes
//! quiet for [`PASTE_IDLE`] counts as over, so that a lost end bracket cannot
//! leave the bindings off.

use std::time::Duration;

use super::decode::ESC;

/// The bytes a host terminal sends before a paste.
pub(super) const PASTE_START: &[u8] = b"\x1b[200~";

/// The bytes a host terminal sends after a paste.
pub(super) const PASTE_END: &[u8] = b"\x1b[201~";

/// How long a paste may go without input before it counts as over.
pub(super) const PASTE_IDLE: Duration = Duration::from_secs(5);

/// How far the bytes seen so far are into a bracket.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct Bracket {
    /// How many of the bracket's bytes the latest bytes match.
    matched: usize,
}

impl Bracket {
    /// Follows `byte`, returning whether it completes `bracket`, which then
    /// starts over. A mismatch starts over at `byte`, which is exact for
    /// brackets whose only `ESC` is their first byte.
    pub(super) fn advance(&mut self, bracket: &[u8], byte: u8) -> bool {
        if bracket.get(self.matched) == Some(&byte) {
            self.matched += 1;
        } else {
            self.matched = usize::from(byte == ESC);
        }
        if self.matched == bracket.len() {
            self.matched = 0;
            return true;
        }
        false
    }

    /// How many of the bracket's bytes the latest bytes spell.
    pub(super) fn seen(self) -> usize {
        self.matched
    }

    /// Whether some of the bracket has been seen.
    pub(super) fn started(self) -> bool {
        self.matched > 0
    }

    /// Whether `byte` carries on a part of `bracket` already seen.
    pub(super) fn extends(self, bracket: &[u8], byte: u8) -> bool {
        self.matched > 0 && bracket.get(self.matched) == Some(&byte)
    }
}
