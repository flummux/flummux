//! The bytes a terminal sends for a key: the inverse of the decoder.

use flummux_protocol::TermModes;

use super::decode::{ESC, FINAL_KEYS, TILDE_KEYS};
use super::{Key, KeyCode, Mods};

/// The xterm modifier parameter: one more than the bits shift 1, meta 2 and
/// ctrl 4.
fn modifier_param(mods: Mods) -> u8 {
    1 + u8::from(mods.shift) + 2 * u8::from(mods.meta) + 4 * u8::from(mods.ctrl)
}

/// The key's byte in `table` for `code`.
fn reverse<K: Copy>(table: &[(K, KeyCode)], code: KeyCode) -> Option<K> {
    table
        .iter()
        .find_map(|(known, candidate)| (*candidate == code).then_some(*known))
}

/// The bytes of a key that is a sequence: `ESC O final`, `ESC [ final`,
/// `ESC [ number ~`, with `1;N` or `;N` carrying modifiers. A key the
/// decoder has no sequence for encodes to nothing.
fn sequence(code: KeyCode, held_mods: Mods, modes: TermModes) -> Vec<u8> {
    let held = held_mods != Mods::default();
    let param = modifier_param(held_mods);
    if let Some(final_byte) = reverse(FINAL_KEYS, code) {
        let ss3 = match code {
            KeyCode::F(_) => true,
            KeyCode::BackTab => false,
            _ => modes.app_cursor,
        };
        return match (held, ss3) {
            (false, true) => vec![ESC, b'O', final_byte],
            (false, false) => vec![ESC, b'[', final_byte],
            (true, _) => format!("\x1b[1;{param}{}", char::from(final_byte)).into_bytes(),
        };
    }
    match (reverse(TILDE_KEYS, code), held) {
        (Some(number), true) => format!("\x1b[{number};{param}~").into_bytes(),
        (Some(number), false) => format!("\x1b[{number}~").into_bytes(),
        (None, _) => Vec::new(),
    }
}

/// The bytes a terminal sends for `key` when the pane is in `modes`.
pub(crate) fn encode_key(key: Key, modes: TermModes) -> Vec<u8> {
    let mut bytes = match key.code {
        KeyCode::Char(c) => c.to_string().into_bytes(),
        KeyCode::Escape => vec![ESC],
        KeyCode::Arrow(_)
        | KeyCode::Home
        | KeyCode::End
        | KeyCode::PageUp
        | KeyCode::PageDown
        | KeyCode::Insert
        | KeyCode::Delete
        | KeyCode::F(_)
        | KeyCode::BackTab => return sequence(key.code, key.mods, modes),
    };
    if key.mods.meta {
        bytes.insert(0, ESC);
    }
    bytes
}
