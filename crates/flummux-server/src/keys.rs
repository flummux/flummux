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
            State::Ss3 { meta } => ss3(meta, byte, out),
            State::Utf8 { buf, need } => self.utf8(buf, need, byte, out),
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
        match byte {
            PREFIX => out.forward.push(PREFIX),
            0x1b => self.state = State::Esc { meta: false },
            0xC2..=0xDF => self.state = utf8_start(byte, 1),
            0xE0..=0xEF => self.state = utf8_start(byte, 2),
            0xF0..=0xF4 => self.state = utf8_start(byte, 3),
            _ => out.key(Key::Char(char::from(byte))),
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
            _ => State::Normal,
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

fn utf8_start(lead: u8, need: usize) -> State {
    State::Utf8 {
        buf: vec![lead],
        need,
    }
}

fn ss3(meta: bool, byte: u8, out: &mut Output) {
    if let Some(dir) = arrow_direction(byte)
        && let Some(modifier) = with_meta(meta, Modifier::None)
    {
        out.key(Key::Arrow(dir, modifier));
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
mod tests {
    use super::*;
    use crate::command::Direction;

    fn feed(bytes: &[u8]) -> Vec<InputAction> {
        PrefixDecoder::default().feed(bytes)
    }

    fn forward(bytes: &[u8]) -> InputAction {
        InputAction::Forward(bytes.to_vec())
    }

    fn key(k: Key) -> InputAction {
        InputAction::Key(k)
    }

    #[test]
    fn plain_bytes_forward() {
        assert_eq!(feed(b"ls\r"), [forward(b"ls\r")]);
    }

    #[test]
    fn double_prefix_sends_literal() {
        assert_eq!(feed(b"\x02\x02"), [forward(b"\x02")]);
        // A literal prefix joins the bytes around it rather than splitting them.
        assert_eq!(feed(b"a\x02\x02b"), [forward(b"a\x02b")]);
    }

    #[test]
    fn prefix_then_char_is_a_key() {
        assert_eq!(
            feed(b"a\x02%b"),
            [forward(b"a"), key(Key::Char('%')), forward(b"b")]
        );
    }

    #[test]
    fn prefix_split_across_reads() {
        let mut keys = PrefixDecoder::default();
        assert_eq!(keys.feed(b"\x02"), []);
        assert_eq!(keys.feed(b"d"), [key(Key::Char('d'))]);
    }

    #[test]
    fn prefix_arrow_forms() {
        let cases: [(&[u8], Key); 4] = [
            (b"\x02\x1b[A", Key::Arrow(Direction::Up, Modifier::None)),
            (b"\x02\x1bOB", Key::Arrow(Direction::Down, Modifier::None)),
            (
                b"\x02\x1b[1;5C",
                Key::Arrow(Direction::Right, Modifier::Ctrl),
            ),
            (
                b"\x02\x1b[1;3D",
                Key::Arrow(Direction::Left, Modifier::Meta),
            ),
        ];
        for (bytes, expected) in cases {
            assert_eq!(feed(bytes), [key(expected)], "{bytes:?}");
        }
        assert_eq!(
            feed(b"\x02\x1b[1B"),
            [key(Key::Arrow(Direction::Down, Modifier::None))]
        );
    }

    #[test]
    fn sequence_split_across_reads() {
        let mut keys = PrefixDecoder::default();
        let bytes = b"\x02\x1b[1;5A";
        for &byte in &bytes[..6] {
            assert_eq!(keys.feed(&[byte]), []);
        }
        assert_eq!(
            keys.feed(&bytes[6..]),
            [key(Key::Arrow(Direction::Up, Modifier::Ctrl))]
        );
        assert_eq!(keys.feed(b"z"), [forward(b"z")]);
    }

    #[test]
    fn unknown_sequence_after_prefix_is_swallowed_whole() {
        assert_eq!(feed(b"\x02\x1b[15~x"), [forward(b"x")]);
        assert_eq!(feed(b"\x02\x1bqx"), [forward(b"x")]);
        assert_eq!(feed(b"\x02\x1b[1;2Ax"), [forward(b"x")]);
        assert_eq!(feed(b"\x02\x1bOPx"), [forward(b"x")]);
    }

    #[test]
    fn overlong_csi_is_abandoned() {
        let mut bytes = b"\x02\x1b[".to_vec();
        bytes.extend([b'1'; 17]);
        bytes.push(b'A');
        let mut keys = PrefixDecoder::default();
        assert_eq!(keys.feed(&bytes), [forward(b"1A")]);
        assert_eq!(keys.feed(b"z"), [forward(b"z")]);
    }

    #[test]
    fn multibyte_char_after_prefix_is_one_key() {
        assert_eq!(feed("\x02é".as_bytes()), [key(Key::Char('é'))]);
        let mut keys = PrefixDecoder::default();
        assert_eq!(keys.feed(b"\x02\xc3"), []);
        assert_eq!(keys.feed(b"\xa9"), [key(Key::Char('é'))]);
        assert_eq!(
            feed("\x02€x".as_bytes()),
            [key(Key::Char('€')), forward(b"x")]
        );
    }

    #[test]
    fn broken_utf8_after_prefix_never_reaches_the_pane() {
        assert_eq!(feed(b"\x02\xc3x"), [forward(b"x")]);
        // The interrupting byte is ordinary input, so a prefix still counts.
        assert_eq!(feed(b"\x02\xe2\x82\x02d"), [key(Key::Char('d'))]);
        assert_eq!(feed(b"\x02\xe0\x80\x80x"), [forward(b"x")]);
    }

    #[test]
    fn four_byte_char_split_across_three_reads_is_one_key() {
        let mut keys = PrefixDecoder::default();
        assert_eq!(keys.feed(b"\x02\xf0\x9f"), []);
        assert_eq!(keys.feed(b"\x98"), []);
        assert_eq!(keys.feed(b"\x80"), [key(Key::Char('😀'))]);
        assert_eq!(keys.feed(b"z"), [forward(b"z")]);
    }

    #[test]
    fn escape_prefixed_arrow_after_prefix_is_a_meta_arrow() {
        let meta_up = key(Key::Arrow(Direction::Up, Modifier::Meta));
        assert_eq!(feed(b"\x02\x1b\x1b[A"), std::slice::from_ref(&meta_up));
        assert_eq!(feed(b"\x02\x1b\x1bOA"), std::slice::from_ref(&meta_up));
        assert_eq!(feed(b"\x02\x1b\x1b[Ax"), [meta_up.clone(), forward(b"x")]);
        let mut keys = PrefixDecoder::default();
        for &byte in b"\x02\x1b\x1b[" {
            assert_eq!(keys.feed(&[byte]), []);
        }
        assert_eq!(keys.feed(b"A"), [meta_up]);
        // Meta with another modifier is no bound key.
        assert_eq!(feed(b"\x02\x1b\x1b[1;5Ax"), [forward(b"x")]);
    }

    #[test]
    fn prefix_after_escape_starts_a_new_key() {
        assert_eq!(feed(b"\x02\x1b\x02d"), [key(Key::Char('d'))]);
        assert_eq!(feed(b"\x02\x1b\x02\x02"), [forward(b"\x02")]);
    }

    #[test]
    fn byte_after_two_escapes_is_swallowed() {
        assert_eq!(feed(b"\x02\x1b\x1bxy"), [forward(b"y")]);
    }

    #[test]
    fn control_byte_aborts_a_sequence_after_prefix() {
        assert_eq!(feed(b"\x02\x1b[\x03"), [forward(b"\x03")]);
        assert_eq!(feed(b"\x02\x1b[1;\x02d"), [key(Key::Char('d'))]);
    }

    #[test]
    fn escape_sequences_without_prefix_are_forwarded() {
        assert_eq!(feed(b"\x1b[A"), [forward(b"\x1b[A")]);
    }
}
