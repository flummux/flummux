//! Keys as typed after the prefix or, for root keys, without it: their
//! model, their tmux names and the decoder that splits a client's raw input
//! into pane bytes, keys, mouse events and focus reports, and pastes, which
//! reach the pane whole.

mod decode;
mod encode;
mod mouse;
mod name;
mod paste;
mod taker;

pub(crate) use decode::{Activity, Decoded, MAX_PENDING, PrefixDecoder, Reports, Under};
pub(crate) use encode::encode_key;
pub(crate) use mouse::{Button, MouseEvent, MouseKind, encode_mouse};
pub(crate) use name::KeyNameError;
#[cfg(test)]
pub(crate) use paste::PASTE_IDLE;
pub(crate) use paste::{PASTE_END, PASTE_START};
pub(crate) use taker::{BoxKind, Taker};

use crate::bindings::TableId;
use crate::command::Direction;

/// The modifiers held with a key. Ctrl on a character is folded into the
/// control character, so `ctrl` is only set on named keys.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Mods {
    /// Control.
    pub(crate) ctrl: bool,
    /// Meta (alt).
    pub(crate) meta: bool,
    /// Shift.
    pub(crate) shift: bool,
}

impl Mods {
    /// Control alone.
    pub(crate) const CTRL: Mods = Mods {
        ctrl: true,
        meta: false,
        shift: false,
    };
    /// Meta alone.
    pub(crate) const META: Mods = Mods {
        ctrl: false,
        meta: true,
        shift: false,
    };
    /// Shift alone.
    pub(crate) const SHIFT: Mods = Mods {
        ctrl: false,
        meta: false,
        shift: true,
    };

    /// Whether every modifier in `other` is held.
    fn contains(self, other: Mods) -> bool {
        (self.ctrl || !other.ctrl) && (self.meta || !other.meta) && (self.shift || !other.shift)
    }

    /// Every modifier held in `self` or `other`.
    fn union(self, other: Mods) -> Mods {
        Mods {
            ctrl: self.ctrl || other.ctrl,
            meta: self.meta || other.meta,
            shift: self.shift || other.shift,
        }
    }
}

/// What a key is, apart from its modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum KeyCode {
    /// A character. Control bytes are the control character itself, so
    /// `Enter` is `'\r'`, `Tab` is `'\t'` and `BSpace` is `'\x7f'`.
    Char(char),
    /// An arrow key.
    Arrow(Direction),
    /// Home.
    Home,
    /// End.
    End,
    /// Page up (`PPage`).
    PageUp,
    /// Page down (`NPage`).
    PageDown,
    /// Insert (`IC`).
    Insert,
    /// Delete (`DC`).
    Delete,
    /// A function key, `F1` to `F12`.
    F(u8),
    /// Shift-Tab (`BTab`).
    BackTab,
    /// Escape, which `C-[` is the same key as.
    Escape,
}

/// A key typed after the prefix or, for a root key, without it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Key {
    /// Which key.
    pub(crate) code: KeyCode,
    /// The modifiers held with it.
    pub(crate) mods: Mods,
}

impl Key {
    /// The single byte this key sends to a terminal, if it is one.
    pub(crate) fn single_byte(self) -> Option<u8> {
        match (self.code, self.mods == Mods::default()) {
            (KeyCode::Char(c), true) => u8::try_from(c).ok().filter(u8::is_ascii),
            _ => None,
        }
    }
}

/// What a client's input asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InputAction {
    /// Bytes to type into the attached pane.
    Forward(Vec<u8>),
    /// Bytes of a bracketed paste, brackets included, to give the attached
    /// pane as they are.
    Paste {
        /// The bytes, as the pane receives them.
        bytes: Vec<u8>,
        /// Whether they hold the paste's start bracket.
        starts: bool,
    },
    /// A key typed for `table`, which may not bind it.
    Key {
        /// The key.
        key: Key,
        /// The table it was typed for: after the prefix, without it, or in
        /// another key table.
        table: TableId,
    },
    /// A mouse event, decoded while `mouse` is on or once the client's
    /// terminal was asked to report the mouse.
    Mouse(MouseEvent),
    /// The host terminal gained (`true`) or lost focus, decoded while
    /// `focus-events` is on or once the client's terminal was asked to report
    /// its focus.
    Focus(bool),
}

impl InputAction {
    /// Whether this is a use of the client: a key, bytes typed, a paste or a
    /// mouse event other than the pointer moving with no button held. A
    /// focus report and pointer motion are the client's terminal reporting
    /// on its own.
    pub(crate) fn is_use(&self) -> bool {
        match self {
            Self::Focus(_) => false,
            Self::Mouse(event) => event.kind != MouseKind::Move,
            Self::Forward(_) | Self::Paste { .. } | Self::Key { .. } => true,
        }
    }

    /// Whether it is typed: anything but a mouse or focus report.
    pub(crate) fn is_typed(&self) -> bool {
        !matches!(self, Self::Mouse(_) | Self::Focus(_))
    }
}

#[cfg(test)]
mod tests;
