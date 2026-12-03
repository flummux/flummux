//! tmux's key names: parsing them and printing the canonical spelling.

use std::fmt;
use std::str::FromStr;

use super::{Key, KeyCode, Mods};
use crate::command::Direction;

/// A string that is not a key name.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown key \"{0}\"")]
pub(crate) struct KeyNameError(pub(crate) String);

/// The named keys. The first name of a key is the one printed; the rest are
/// aliases that parse to it.
const NAMED: &[(&str, KeyCode)] = &[
    ("Up", KeyCode::Arrow(Direction::Up)),
    ("Down", KeyCode::Arrow(Direction::Down)),
    ("Left", KeyCode::Arrow(Direction::Left)),
    ("Right", KeyCode::Arrow(Direction::Right)),
    ("Home", KeyCode::Home),
    ("End", KeyCode::End),
    ("PPage", KeyCode::PageUp),
    ("PageUp", KeyCode::PageUp),
    ("NPage", KeyCode::PageDown),
    ("PageDown", KeyCode::PageDown),
    ("IC", KeyCode::Insert),
    ("Insert", KeyCode::Insert),
    ("DC", KeyCode::Delete),
    ("Delete", KeyCode::Delete),
    ("BTab", KeyCode::BackTab),
    ("Space", KeyCode::Char(' ')),
    ("Enter", KeyCode::Char('\r')),
    ("Tab", KeyCode::Char('\t')),
    ("BSpace", KeyCode::Char('\x7f')),
    ("Escape", KeyCode::Escape),
];

/// Modifier prefixes, in the order they are printed.
const MOD_PREFIXES: [(&str, Mods); 3] =
    [("C-", Mods::CTRL), ("M-", Mods::META), ("S-", Mods::SHIFT)];

/// The highest function key.
const MAX_FUNCTION_KEY: u8 = 12;

/// The control character a letter, `Space` or one of ``@[\]^_?`` becomes
/// under Ctrl, as in tmux.
fn fold_ctrl(c: char) -> Option<char> {
    match c {
        ' ' => Some('\0'),
        '?' => Some('\x7f'),
        '@'..='_' | 'a'..='z' => u8::try_from(c).ok().map(|byte| char::from(byte & 0x1f)),
        _ => None,
    }
}

/// `code` held with `mods`, if tmux has such a key.
fn with_mods(code: KeyCode, mods: Mods) -> Option<Key> {
    let KeyCode::Char(c) = code else {
        let plain = code != KeyCode::Escape || !(mods.ctrl || mods.shift);
        return plain.then_some(Key { code, mods });
    };
    if mods.shift {
        return None;
    }
    let c = if mods.ctrl { fold_ctrl(c)? } else { c };
    let code = if c == '\x1b' {
        KeyCode::Escape
    } else {
        KeyCode::Char(c)
    };
    Some(Key {
        code,
        mods: Mods {
            ctrl: false,
            ..mods
        },
    })
}

/// The key a name without modifiers stands for.
fn parse_code(name: &str) -> Option<KeyCode> {
    if let Some((_, code)) = NAMED.iter().find(|(known, _)| *known == name) {
        return Some(*code);
    }
    if let Some(n) = name.strip_prefix('F').and_then(|n| n.parse::<u8>().ok())
        && (1..=MAX_FUNCTION_KEY).contains(&n)
        && name == format!("F{n}")
    {
        return Some(KeyCode::F(n));
    }
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c != '\x1b' => Some(KeyCode::Char(c)),
        _ => None,
    }
}

impl FromStr for Key {
    type Err = KeyNameError;

    fn from_str(name: &str) -> Result<Key, KeyNameError> {
        let err = || KeyNameError(name.to_owned());
        let mut mods = Mods::default();
        let mut rest = name;
        while let Some((held, tail)) = MOD_PREFIXES
            .iter()
            .find_map(|(prefix, held)| rest.strip_prefix(prefix).map(|tail| (*held, tail)))
        {
            if mods.contains(held) {
                return Err(err());
            }
            mods = mods.union(held);
            rest = tail;
        }
        let code = parse_code(rest).ok_or_else(err)?;
        with_mods(code, mods).ok_or_else(err)
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (prefix, held) in MOD_PREFIXES {
            if self.mods.contains(held) {
                f.write_str(prefix)?;
            }
        }
        if let Some((name, _)) = NAMED.iter().find(|(_, code)| *code == self.code) {
            return f.write_str(name);
        }
        match self.code {
            KeyCode::F(n) => write!(f, "F{n}"),
            KeyCode::Char('\0') => f.write_str("C-Space"),
            KeyCode::Char(c @ '\u{1}'..='\u{1a}') => {
                let letter = u8::try_from(c).map_or('?', |byte| char::from(byte | 0x60));
                write!(f, "C-{letter}")
            }
            KeyCode::Char(c @ '\u{1c}'..='\u{1f}') => {
                let symbol = u8::try_from(c).map_or('?', |byte| char::from(byte | 0x40));
                write!(f, "C-{symbol}")
            }
            KeyCode::Char(c) => write!(f, "{c}"),
            other => write!(f, "{other:?}"),
        }
    }
}

#[cfg(test)]
mod tests;
