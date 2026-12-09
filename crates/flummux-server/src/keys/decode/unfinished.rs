//! How far bytes forwarded without being decoded are into a key, so that a
//! key whose start was swallowed can have its rest swallowed too.

use std::time::Instant;

use super::State;
use super::sequence::{ESC, utf8_need};

/// Where bytes forwarded as they are stopped within a key, as the decoder
/// would have read them.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Unfinished {
    /// Between keys.
    #[default]
    Idle,
    /// After an escape.
    Esc,
    /// Inside `ESC [`.
    Csi,
    /// Inside `ESC O`.
    Ss3,
    /// Inside a multi-byte character, with `need` bytes to come.
    Utf8 { need: usize },
}

impl Unfinished {
    /// Where the bytes stop once `byte` follows them.
    pub(super) fn after(self, byte: u8) -> Self {
        match (self, byte) {
            (Self::Csi, 0x40..=0x7E) | (Self::Ss3, 0x20..) => Self::Idle,
            (Self::Esc, b'[') | (Self::Csi, 0x20..) => Self::Csi,
            (Self::Esc, b'O') => Self::Ss3,
            (Self::Utf8 { need }, 0x80..=0xBF) => match need {
                0 | 1 => Self::Idle,
                _ => Self::Utf8 { need: need - 1 },
            },
            (_, ESC) => Self::Esc,
            (_, byte) => utf8_need(byte).map_or(Self::Idle, |need| Self::Utf8 { need }),
        }
    }

    /// The decoder's state for the rest of the key, which is held until
    /// `due` when it is an escape. `None` between keys.
    pub(super) fn held(self, due: Instant) -> Option<State> {
        Some(match self {
            Self::Idle => return None,
            Self::Esc => State::Esc { meta: false, due },
            Self::Csi => State::Csi {
                params: Vec::new(),
                meta: false,
            },
            Self::Ss3 => State::Ss3 { meta: false },
            Self::Utf8 { need } => State::Skip { need },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after_all(bytes: &[u8]) -> Unfinished {
        bytes
            .iter()
            .fold(Unfinished::Idle, |tail, &byte| tail.after(byte))
    }

    #[test]
    fn follows_keys_to_their_end() {
        for (bytes, tail) in [
            (&b"ab"[..], Unfinished::Idle),
            (b"a\x1b", Unfinished::Esc),
            (b"\x1b\x1b", Unfinished::Esc),
            (b"\x1b[1;5", Unfinished::Csi),
            (b"\x1b[1;5A", Unfinished::Idle),
            (b"\x1b[<0;5\x7f", Unfinished::Csi),
            (b"\x1b[1\x1b", Unfinished::Esc),
            (b"\x1b[1\r", Unfinished::Idle),
            (b"\x1bO", Unfinished::Ss3),
            (b"\x1bOP", Unfinished::Idle),
            (b"\x1ba", Unfinished::Idle),
            (b"\x1b\xc3", Unfinished::Utf8 { need: 1 }),
            (b"\xf0\x9f", Unfinished::Utf8 { need: 2 }),
            (b"\xf0\x9f\x99\x82", Unfinished::Idle),
            (b"\xc3a", Unfinished::Idle),
            (b"\xc3\x1b", Unfinished::Esc),
        ] {
            assert_eq!(after_all(bytes), tail, "{bytes:?}");
        }
    }
}
