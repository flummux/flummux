//! The prefix key: splits a client's raw input into bytes for the pane and
//! multiplexer keys, like tmux's `C-b`.

use crate::command::Direction;

/// The prefix key, `C-b`.
pub(crate) const PREFIX: u8 = 0x02;

/// Most parameter bytes a control sequence may carry before it is abandoned.
const MAX_CSI_LEN: usize = 16;

/// The modifier held with an arrow key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Modifier {
    /// No modifier.
    None,
    /// Control.
    Ctrl,
    /// Meta (alt).
    Meta,
}

/// A key typed after the prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Key {
    /// A character; control bytes are the control character itself.
    Char(char),
    /// An arrow key with its modifier.
    Arrow(Direction, Modifier),
}

/// What a client's input asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InputAction {
    /// Bytes to type into the attached pane.
    Forward(Vec<u8>),
    /// A key typed after the prefix.
    Key(Key),
}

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
    Utf8 { buf: Vec<u8>, need: usize },
    /// Inside a multi-byte character that is not a key: how many bytes remain.
    Skip { need: usize },
}

/// Decoded output of one `feed`, with adjacent forwarded bytes coalesced.
#[derive(Debug, Default)]
struct Output {
    actions: Vec<InputAction>,
    forward: Vec<u8>,
}

impl Output {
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
    /// Decodes `bytes`, coalescing adjacent forwarded bytes into one action.
    pub(crate) fn feed(&mut self, bytes: &[u8]) -> Vec<InputAction> {
        let mut out = Output::default();
        for &byte in bytes {
            self.step(byte, &mut out);
        }
        out.finish()
    }

    fn step(&mut self, byte: u8, out: &mut Output) {
        match std::mem::take(&mut self.state) {
            State::Normal => self.normal(byte, out),
            State::Prefix => self.prefix(byte, out),
            State::Esc { meta } => self.esc(meta, byte),
            State::Csi { params, meta } => self.csi(params, meta, byte, out),
            State::Ss3 { meta } => self.ss3(meta, byte, out),
            State::Utf8 { buf, need } => self.utf8(buf, need, byte, out),
            State::Skip { need } => self.skip(need, byte, out),
        }
    }

    fn normal(&mut self, byte: u8, out: &mut Output) {
        if byte == PREFIX {
            self.state = State::Prefix;
        } else {
            out.forward.push(byte);
        }
    }

    fn prefix(&mut self, byte: u8, out: &mut Output) {
        match (byte, utf8_need(byte)) {
            (PREFIX, _) => out.forward.push(PREFIX),
            (0x1b, _) => self.state = State::Esc { meta: false },
            (_, Some(need)) => {
                self.state = State::Utf8 {
                    buf: vec![byte],
                    need,
                };
            }
            (_, None) => out.key(Key::Char(char::from(byte))),
        }
    }

    fn esc(&mut self, meta: bool, byte: u8) {
        self.state = match byte {
            b'[' => State::Csi {
                params: Vec::new(),
                meta,
            },
            b'O' => State::Ss3 { meta },
            0x1b => State::Esc { meta: true },
            PREFIX => State::Prefix,
            _ => utf8_need(byte).map_or(State::Normal, |need| State::Skip { need }),
        };
    }

    fn csi(&mut self, mut params: Vec<u8>, meta: bool, byte: u8, out: &mut Output) {
        if byte < 0x20 {
            self.normal(byte, out);
            return;
        }
        if (0x40..=0x7E).contains(&byte) {
            if let Some(dir) = arrow_direction(byte)
                && let Some(modifier) = csi_modifier(&params).and_then(|m| with_meta(meta, m))
            {
                out.key(Key::Arrow(dir, modifier));
            }
            return;
        }
        params.push(byte);
        if params.len() < MAX_CSI_LEN {
            self.state = State::Csi { params, meta };
        }
    }

    fn ss3(&mut self, meta: bool, byte: u8, out: &mut Output) {
        if byte < 0x20 {
            self.normal(byte, out);
            return;
        }
        if let Some(dir) = arrow_direction(byte)
            && let Some(modifier) = with_meta(meta, Modifier::None)
        {
            out.key(Key::Arrow(dir, modifier));
        }
    }

    fn skip(&mut self, need: usize, byte: u8, out: &mut Output) {
        if byte & 0xC0 != 0x80 {
            self.normal(byte, out);
        } else if need > 1 {
            self.state = State::Skip { need: need - 1 };
        }
    }

    fn utf8(&mut self, mut buf: Vec<u8>, need: usize, byte: u8, out: &mut Output) {
        if byte & 0xC0 != 0x80 {
            self.normal(byte, out);
            return;
        }
        buf.push(byte);
        if need > 1 {
            self.state = State::Utf8 {
                buf,
                need: need - 1,
            };
        } else if let Some(c) = std::str::from_utf8(&buf)
            .ok()
            .and_then(|s| s.chars().next())
        {
            out.key(Key::Char(c));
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

/// `modifier` with Meta added by an escape prefix, if that is a key.
fn with_meta(meta: bool, modifier: Modifier) -> Option<Modifier> {
    match (meta, modifier) {
        (false, modifier) => Some(modifier),
        (true, Modifier::None | Modifier::Meta) => Some(Modifier::Meta),
        (true, Modifier::Ctrl) => None,
    }
}

fn arrow_direction(final_byte: u8) -> Option<Direction> {
    match final_byte {
        b'A' => Some(Direction::Up),
        b'B' => Some(Direction::Down),
        b'C' => Some(Direction::Right),
        b'D' => Some(Direction::Left),
        _ => None,
    }
}

fn csi_modifier(params: &[u8]) -> Option<Modifier> {
    match params {
        b"" | b"1" => Some(Modifier::None),
        b"1;5" => Some(Modifier::Ctrl),
        b"1;3" => Some(Modifier::Meta),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
