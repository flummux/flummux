//! Splits a client's raw input into bytes for the pane and keys typed after
//! the prefix.

use super::{InputAction, Key, KeyCode, Mods};
use crate::bindings::KeyTable;
use crate::command::Direction;

/// Most parameter bytes a control sequence may carry before it is abandoned.
const MAX_CSI_LEN: usize = 16;

/// The escape byte, which starts every control sequence and Meta key.
const ESC: u8 = 0x1b;

/// Keys named by the final byte of `ESC [` and `ESC O` sequences.
const FINAL_KEYS: &[(u8, KeyCode)] = &[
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
const TILDE_KEYS: &[(u32, KeyCode)] = &[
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

/// Where the decoder is within a key.
#[derive(Debug, Default)]
enum State {
    /// Between keys.
    #[default]
    Normal,
    /// The prefix was seen; the next key is a multiplexer key.
    Prefix,
    /// An escape after the prefix. `meta` when it followed another escape,
    /// which is how terminals that send Meta as an escape prefix send it.
    Esc { meta: bool },
    /// Inside `ESC [`, holding the parameter bytes so far.
    Csi { params: Vec<u8>, meta: bool },
    /// Inside `ESC O`.
    Ss3 { meta: bool },
    /// Inside a multi-byte character: the bytes so far and how many remain.
    Utf8 {
        buf: Vec<u8>,
        need: usize,
        meta: bool,
    },
    /// Inside a multi-byte character that is not a key: how many bytes remain.
    Skip { need: usize },
}

/// Decoded output of one `feed`, with adjacent forwarded bytes coalesced.
#[derive(Debug)]
struct Output<'a> {
    keys: &'a KeyTable,
    actions: Vec<InputAction>,
    forward: Vec<u8>,
}

impl<'a> Output<'a> {
    fn new(keys: &'a KeyTable) -> Self {
        Output {
            keys,
            actions: Vec::new(),
            forward: Vec::new(),
        }
    }

    fn key(&mut self, key: Key) {
        self.flush();
        self.actions.push(InputAction::Key(key));
    }

    fn flush(&mut self) {
        if !self.forward.is_empty() {
            self.actions
                .push(InputAction::Forward(std::mem::take(&mut self.forward)));
        }
    }

    fn finish(mut self) -> Vec<InputAction> {
        self.flush();
        self.actions
    }
}

/// Decodes one client's input. Terminals deliver keys in arbitrary chunks, so
/// a key may start in one read and end in the next.
#[derive(Debug, Default)]
pub(crate) struct PrefixDecoder {
    state: State,
}

impl PrefixDecoder {
    /// Decodes `bytes` under `keys`' prefixes, coalescing adjacent forwarded
    /// bytes into one action.
    pub(crate) fn feed(&mut self, bytes: &[u8], keys: &KeyTable) -> Vec<InputAction> {
        let mut out = Output::new(keys);
        for &byte in bytes {
            self.step(byte, &mut out);
        }
        out.finish()
    }

    fn step(&mut self, byte: u8, out: &mut Output<'_>) {
        match std::mem::take(&mut self.state) {
            State::Normal => self.normal(byte, out),
            State::Prefix => self.prefix(byte, out),
            State::Esc { meta } => self.esc(meta, byte, out),
            State::Csi { params, meta } => self.csi(params, meta, byte, out),
            State::Ss3 { meta } => self.ss3(meta, byte, out),
            State::Utf8 { buf, need, meta } => self.utf8(buf, need, meta, byte, out),
            State::Skip { need } => self.skip(need, byte, out),
        }
    }

    fn normal(&mut self, byte: u8, out: &mut Output<'_>) {
        if out.keys.is_prefix(byte) {
            self.state = State::Prefix;
        } else {
            out.forward.push(byte);
        }
    }

    fn prefix(&mut self, byte: u8, out: &mut Output<'_>) {
        match byte {
            ESC => self.state = State::Esc { meta: false },
            _ => self.character(byte, false, out),
        }
    }

    /// A character key: the start of a multi-byte one, or a single byte.
    fn character(&mut self, byte: u8, meta: bool, out: &mut Output<'_>) {
        if let Some(need) = utf8_need(byte) {
            self.state = State::Utf8 {
                buf: vec![byte],
                need,
                meta,
            };
        } else {
            out.key(char_key(char::from(byte), meta));
        }
    }

    fn esc(&mut self, meta: bool, byte: u8, out: &mut Output<'_>) {
        match byte {
            b'[' => {
                self.state = State::Csi {
                    params: Vec::new(),
                    meta,
                };
            }
            b'O' => self.state = State::Ss3 { meta },
            ESC => self.state = State::Esc { meta: true },
            _ if out.keys.is_prefix(byte) => self.state = State::Prefix,
            _ if meta => {
                self.state = utf8_need(byte).map_or(State::Normal, |need| State::Skip { need });
            }
            _ => self.character(byte, true, out),
        }
    }

    fn csi(&mut self, mut params: Vec<u8>, meta: bool, byte: u8, out: &mut Output<'_>) {
        if byte < 0x20 {
            self.normal(byte, out);
            return;
        }
        if (0x40..=0x7E).contains(&byte) {
            if let Some(key) = csi_key(&params, byte, meta) {
                out.key(key);
            }
            return;
        }
        params.push(byte);
        if params.len() < MAX_CSI_LEN {
            self.state = State::Csi { params, meta };
        }
    }

    fn ss3(&mut self, meta: bool, byte: u8, out: &mut Output<'_>) {
        if byte < 0x20 {
            self.normal(byte, out);
            return;
        }
        if let Some(code) = lookup(FINAL_KEYS, &byte) {
            out.key(with_meta(code, Mods::default(), meta));
        }
    }

    fn skip(&mut self, need: usize, byte: u8, out: &mut Output<'_>) {
        if byte & 0xC0 != 0x80 {
            self.normal(byte, out);
        } else if need > 1 {
            self.state = State::Skip { need: need - 1 };
        }
    }

    fn utf8(&mut self, mut buf: Vec<u8>, need: usize, meta: bool, byte: u8, out: &mut Output<'_>) {
        if byte & 0xC0 != 0x80 {
            self.normal(byte, out);
            return;
        }
        buf.push(byte);
        if need > 1 {
            self.state = State::Utf8 {
                buf,
                need: need - 1,
                meta,
            };
        } else if let Some(c) = std::str::from_utf8(&buf)
            .ok()
            .and_then(|s| s.chars().next())
        {
            out.key(char_key(c, meta));
        }
    }
}

/// How many continuation bytes follow `lead`, if it starts a multi-byte
/// character.
fn utf8_need(lead: u8) -> Option<usize> {
    match lead {
        0xC2..=0xDF => Some(1),
        0xE0..=0xEF => Some(2),
        0xF0..=0xF4 => Some(3),
        _ => None,
    }
}

fn lookup<K: PartialEq>(table: &[(K, KeyCode)], wanted: &K) -> Option<KeyCode> {
    table
        .iter()
        .find_map(|(known, code)| (known == wanted).then_some(*code))
}

fn char_key(c: char, meta: bool) -> Key {
    with_meta(KeyCode::Char(c), Mods::default(), meta)
}

/// `code` with `mods`, plus Meta when an escape prefix added it.
fn with_meta(code: KeyCode, mods: Mods, meta: bool) -> Key {
    Key {
        code,
        mods: Mods {
            meta: mods.meta || meta,
            ..mods
        },
    }
}

/// A parameter made only of digits.
fn parse_digits(field: &str) -> Option<u32> {
    field
        .bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| field.parse().ok())
        .flatten()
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
        Some(field) => Some(parse_digits(field)?),
        None => None,
    };
    let modifier = match second {
        Some(field) => parse_digits(field)?,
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
fn csi_key(params: &[u8], final_byte: u8, meta: bool) -> Option<Key> {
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
