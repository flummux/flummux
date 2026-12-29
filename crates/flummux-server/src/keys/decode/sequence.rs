//! What byte sequences mean, without any state: the escape byte, the key
//! tables shared with the encoder, and the parsers for a finished sequence.

use super::super::{Key, KeyCode, Mods};
use crate::bindings::decimal;
use crate::command::Direction;

/// The escape byte, which starts every control sequence and Meta key.
pub(in crate::keys) const ESC: u8 = 0x1b;

/// Keys named by the final byte of `ESC [` and `ESC O` sequences.
pub(in crate::keys) const FINAL_KEYS: &[(u8, KeyCode)] = &[
    (b'A', KeyCode::Arrow(Direction::Up)),
    (b'B', KeyCode::Arrow(Direction::Down)),
    (b'C', KeyCode::Arrow(Direction::Right)),
    (b'D', KeyCode::Arrow(Direction::Left)),
    (b'H', KeyCode::Home),
    (b'F', KeyCode::End),
    (b'Z', KeyCode::BackTab),
    (b'P', KeyCode::F(1)),
    (b'Q', KeyCode::F(2)),
    (b'R', KeyCode::F(3)),
    (b'S', KeyCode::F(4)),
];

/// Keys named by the number in an `ESC [ number ~` sequence.
pub(in crate::keys) const TILDE_KEYS: &[(u32, KeyCode)] = &[
    (1, KeyCode::Home),
    (2, KeyCode::Insert),
    (3, KeyCode::Delete),
    (4, KeyCode::End),
    (5, KeyCode::PageUp),
    (6, KeyCode::PageDown),
    (7, KeyCode::Home),
    (8, KeyCode::End),
    (11, KeyCode::F(1)),
    (12, KeyCode::F(2)),
    (13, KeyCode::F(3)),
    (14, KeyCode::F(4)),
    (15, KeyCode::F(5)),
    (17, KeyCode::F(6)),
    (18, KeyCode::F(7)),
    (19, KeyCode::F(8)),
    (20, KeyCode::F(9)),
    (21, KeyCode::F(10)),
    (23, KeyCode::F(11)),
    (24, KeyCode::F(12)),
];

/// How many continuation bytes follow `lead`, if it starts a multi-byte
/// character.
pub(super) fn utf8_need(lead: u8) -> Option<usize> {
    match lead {
        0xC2..=0xDF => Some(1),
        0xE0..=0xEF => Some(2),
        0xF0..=0xF4 => Some(3),
        _ => None,
    }
}

pub(super) fn lookup<K: PartialEq>(table: &[(K, KeyCode)], wanted: &K) -> Option<KeyCode> {
    table
        .iter()
        .find_map(|(known, code)| (known == wanted).then_some(*code))
}

/// The key that `byte` typed alone is.
pub(super) fn byte_code(byte: u8) -> KeyCode {
    if byte == ESC {
        KeyCode::Escape
    } else {
        KeyCode::Char(char::from(byte))
    }
}

pub(super) fn char_key(c: char, meta: bool) -> Key {
    with_meta(KeyCode::Char(c), Mods::default(), meta)
}

/// `code` with `mods`, plus Meta when an escape prefix added it.
pub(super) fn with_meta(code: KeyCode, mods: Mods, meta: bool) -> Key {
    Key {
        code,
        mods: Mods {
            meta: mods.meta || meta,
            ..mods
        },
    }
}

/// The number and modifiers of `ESC [ number ; modifier`. The xterm modifier
/// parameter is one more than the bits shift 1, meta 2 and ctrl 4.
fn csi_params(params: &[u8]) -> Option<(Option<u32>, Mods)> {
    let mut fields = std::str::from_utf8(params)
        .ok()?
        .split(';')
        .map(|field| (!field.is_empty()).then_some(field));
    let first = fields.next()?;
    let second = fields.next().flatten();
    if fields.next().is_some() {
        return None;
    }
    let number = match first {
        Some(field) => Some(decimal(field)?),
        None => None,
    };
    let modifier = match second {
        Some(field) => decimal(field)?,
        None => 1,
    };
    let bits = modifier.checked_sub(1).filter(|bits| *bits < 8)?;
    let mods = Mods {
        shift: bits & 1 != 0,
        meta: bits & 2 != 0,
        ctrl: bits & 4 != 0,
    };
    Some((number, mods))
}

/// The key a finished `ESC [ params final` sequence stands for.
pub(super) fn csi_key(params: &[u8], final_byte: u8, meta: bool) -> Option<Key> {
    let (number, mods) = csi_params(params)?;
    let code = if final_byte == b'~' {
        lookup(TILDE_KEYS, &number?)
    } else if matches!(number, None | Some(1)) {
        lookup(FINAL_KEYS, &final_byte)
    } else {
        None
    }?;
    Some(with_meta(code, mods, meta))
}
