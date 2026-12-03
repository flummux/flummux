//! Keys as typed after the prefix or, for root keys, without it: their
//! model, their tmux names and the decoder that splits a client's raw input
//! into pane bytes, keys, mouse events and focus reports.

mod decode;
mod encode;
mod mouse;
mod name;

pub(crate) use decode::PrefixDecoder;
pub(crate) use encode::encode_key;
pub(crate) use mouse::{Button, MouseEvent, MouseKind, encode_mouse};
pub(crate) use name::KeyNameError;

use flummux_config::Table;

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

    /// Whether a terminal sends this key as a sequence that starts with
    /// Escape.
    pub(crate) fn starts_with_escape(self) -> bool {
        self.mods.meta || !matches!(self.code, KeyCode::Char(_))
    }
}

/// What a client's input asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InputAction {
    /// Bytes to type into the attached pane.
    Forward(Vec<u8>),
    /// A key that is bound in `table`.
    Key {
        /// The key.
        key: Key,
        /// The table it was typed for: after the prefix, or without it.
        table: Table,
    },
    /// A mouse event, decoded while `mouse` is on.
    Mouse(MouseEvent),
    /// The host terminal gained (`true`) or lost focus, decoded while
    /// `focus-events` is on.
    Focus(bool),
}

#[cfg(test)]
mod tests;
