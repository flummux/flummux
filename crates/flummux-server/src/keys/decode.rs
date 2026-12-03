//! Splits a client's raw input into bytes for the pane, keys typed after the
//! prefix or bound at the root, mouse events and focus reports.

use std::time::{Duration, Instant};

use flummux_config::Table;

use super::mouse::decode_sgr;
use super::{InputAction, Key, KeyCode, Mods, MouseEvent};
use crate::bindings::KeyTable;
use crate::command::Direction;

/// Most parameter bytes a control sequence may carry before it is abandoned.
const MAX_CSI_LEN: usize = 16;

/// Most parameter bytes of an SGR mouse report, whose coordinates grow with
/// the terminal.
const MAX_MOUSE_LEN: usize = 32;

/// How long a key left part way is held at least, so that the rest of it,
/// arriving in a read of its own, is not mistaken for new input.
const MIN_PARTIAL_HOLD: Duration = Duration::from_millis(1);

/// The escape byte, which starts every control sequence and Meta key.
pub(super) const ESC: u8 = 0x1b;

/// Keys named by the final byte of `ESC [` and `ESC O` sequences.
pub(super) const FINAL_KEYS: &[(u8, KeyCode)] = &[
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
pub(super) const TILDE_KEYS: &[(u32, KeyCode)] = &[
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
    /// Nothing more by `due` makes it a key of its own.
    Esc { meta: bool, due: Instant },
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
    /// A repeatable key was typed; keys typed until `until` need no prefix.
    Repeat { until: Instant },
}

/// Decoded output of one `feed`, with adjacent forwarded bytes coalesced.
#[derive(Debug)]
struct Output<'a> {
    keys: &'a KeyTable,
    now: Instant,
    actions: Vec<InputAction>,
    forward: Vec<u8>,
}

impl<'a> Output<'a> {
    fn new(keys: &'a KeyTable, now: Instant) -> Self {
        Output {
            keys,
            now,
            actions: Vec::new(),
            forward: Vec::new(),
        }
    }

    fn key(&mut self, key: Key, table: Table) {
        self.flush();
        self.actions.push(InputAction::Key { key, table });
    }

    fn mouse(&mut self, event: MouseEvent) {
        self.flush();
        self.actions.push(InputAction::Mouse(event));
    }

    fn focus(&mut self, gained: bool) {
        self.flush();
        self.actions.push(InputAction::Focus(gained));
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
    /// The table the key being decoded is looked up in.
    table: Table,
    /// When a root or repeat key that stopped part way is given up on and
    /// forwarded.
    partial_due: Option<Instant>,
    /// The bytes of a key typed in repeat mode or without the prefix, kept so
    /// that a key that is not a binding can still reach the pane as it was
    /// typed.
    typed: Option<Vec<u8>>,
    /// Whether the prefix was pressed since [`PrefixDecoder::take_prefix_press`]
    /// was last called. A bare prefix yields no action, yet it is a key typed.
    prefix_pressed: bool,
}

impl PrefixDecoder {
    /// Decodes `bytes`, which arrived at `now`, under `keys`' prefixes,
    /// coalescing adjacent forwarded bytes into one action. A repeat that ran
    /// out before `now` is over, and so is a held Escape that was due, so the
    /// result does not depend on whether a deadline was handled first.
    pub(crate) fn feed(&mut self, bytes: &[u8], now: Instant, keys: &KeyTable) -> Vec<InputAction> {
        let mut actions = self.expire(now, keys);
        let mut out = Output::new(keys, now);
        for &byte in bytes {
            self.step(byte, &mut out);
        }
        if !bytes.is_empty() {
            self.settle(&mut out);
        }
        actions.extend(out.finish());
        actions
    }

    /// What to do with a key left part way at the end of a read. A root key
    /// that no binding can match is typed text and goes on at once, so that
    /// a lone Escape never waits. Any other root key, and any key typed in
    /// the repeat window, whose bytes reach the pane unless it is a binding,
    /// is given `escape-time`. A key typed straight after the prefix waits
    /// as long as it takes: it never reaches the pane.
    fn settle(&mut self, out: &mut Output<'_>) {
        self.partial_due = None;
        if self.table != Table::Root && self.typed.is_none() {
            return;
        }
        match self.state {
            State::Esc { .. } | State::Csi { .. } | State::Ss3 { .. }
                if self.table == Table::Root && !out.keys.escape_starts_binding() =>
            {
                self.state = State::Normal;
                self.dropped(out);
            }
            State::Csi { .. } | State::Ss3 { .. } | State::Utf8 { .. } | State::Skip { .. } => {
                self.partial_due = Some(out.now + out.keys.escape_time().max(MIN_PARTIAL_HOLD));
            }
            _ => {}
        }
    }

    /// Whether the prefix was pressed since the last call. Pressing it yields
    /// no action until the key after it, so this is how a caller learns that
    /// the client typed.
    pub(crate) fn take_prefix_press(&mut self) -> bool {
        std::mem::take(&mut self.prefix_pressed)
    }

    /// When a held Escape becomes a key of its own, or a key that stopped part
    /// way (a root key, or one typed in the repeat window) is forwarded, if
    /// either is waiting.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        match self.state {
            State::Esc { due, .. } => Some(due),
            State::Csi { .. } | State::Ss3 { .. } | State::Utf8 { .. } | State::Skip { .. } => {
                self.partial_due
            }
            _ => None,
        }
    }

    /// Ends a held Escape that nothing followed by `now`, returning the key
    /// it was, or the bytes it was typed as in repeat mode. A root or repeat
    /// key left part way that long is forwarded as typed.
    pub(crate) fn expire(&mut self, now: Instant, keys: &KeyTable) -> Vec<InputAction> {
        if self.deadline().is_none_or(|due| now < due) {
            return Vec::new();
        }
        let mut out = Output::new(keys, now);
        match std::mem::take(&mut self.state) {
            State::Esc { meta, .. } => {
                self.emit(with_meta(KeyCode::Escape, Mods::default(), meta), &mut out);
            }
            _ => self.dropped(&mut out),
        }
        out.finish()
    }

    /// Forgets a half-typed key and any repeat in progress, returning the
    /// bytes typed of a key that never finished: they are the pane's input.
    pub(crate) fn reset(&mut self) -> Vec<InputAction> {
        let typed = self.typed.take().filter(|typed| !typed.is_empty());
        *self = PrefixDecoder::default();
        typed.map(InputAction::Forward).into_iter().collect()
    }

    fn step(&mut self, byte: u8, out: &mut Output<'_>) {
        let state = std::mem::take(&mut self.state);
        if let (Some(typed), false) = (&mut self.typed, matches!(state, State::Repeat { .. })) {
            typed.push(byte);
        }
        match state {
            State::Normal => self.normal(byte, out),
            State::Prefix => self.prefix(byte, out),
            State::Esc { meta, .. } => self.esc(meta, byte, out),
            State::Csi { params, meta } => self.csi(params, meta, byte, out),
            State::Ss3 { meta } => self.ss3(meta, byte, out),
            State::Utf8 { buf, need, meta } => self.utf8(buf, need, meta, byte, out),
            State::Skip { need } => self.skip(need, byte, out),
            State::Repeat { until } => self.repeat(until, byte, out),
        }
    }

    fn repeat(&mut self, until: Instant, byte: u8, out: &mut Output<'_>) {
        if out.now > until {
            self.normal(byte, out);
        } else if out.keys.is_prefix(byte) {
            self.press_prefix();
        } else {
            self.table = Table::Prefix;
            self.typed = Some(vec![byte]);
            self.prefix(byte, out);
        }
    }

    /// A finished key: a command key, or the bytes typed if the key is not
    /// one that fires. After the prefix, only repeat mode keeps the bytes, and
    /// there a key that does not repeat falls through to the root table, as in
    /// tmux. A root key that is not bound is typed text, whatever it decoded
    /// to.
    fn emit(&mut self, key: Key, out: &mut Output<'_>) {
        let table = self.table;
        let typed = self.typed.take();
        if table == Table::Root {
            match typed {
                Some(typed) if out.keys.root(&key).is_none() => out.forward.extend(typed),
                _ => out.key(key, table),
            }
            return;
        }
        let repeats = out.keys.repeats(&key);
        match typed {
            Some(_) if !repeats && out.keys.root(&key).is_some() => out.key(key, Table::Root),
            Some(typed) if !repeats => out.forward.extend(typed),
            _ => out.key(key, table),
        }
        if repeats {
            self.state = State::Repeat {
                until: out.now + out.keys.repeat_time(),
            };
        }
    }

    /// A key that ended without being one: what was typed of it reaches the
    /// pane when it was typed in repeat mode.
    fn dropped(&mut self, out: &mut Output<'_>) {
        if let Some(typed) = self.typed.take() {
            out.forward.extend(typed);
        }
    }

    /// A key cut short by `byte`, which is then read as ordinary input.
    fn abort(&mut self, byte: u8, out: &mut Output<'_>) {
        if let Some(mut typed) = self.typed.take() {
            typed.pop();
            out.forward.extend(typed);
        }
        self.normal(byte, out);
    }

    /// The prefix was typed: the next key is a multiplexer key.
    fn press_prefix(&mut self) {
        self.state = State::Prefix;
        self.prefix_pressed = true;
    }

    /// A byte between keys. It is forwarded as it is unless a root key might
    /// be bound, in which case it starts a key of the root table.
    fn normal(&mut self, byte: u8, out: &mut Output<'_>) {
        if out.keys.is_prefix(byte) {
            self.table = Table::Prefix;
            self.press_prefix();
        } else if !out.keys.decodes_all() {
            out.forward.push(byte);
        } else {
            self.table = Table::Root;
            self.typed = Some(vec![byte]);
            self.prefix(byte, out);
        }
    }

    fn prefix(&mut self, byte: u8, out: &mut Output<'_>) {
        match byte {
            ESC => self.state = Self::held_escape(false, out),
            _ => self.character(byte, false, out),
        }
    }

    /// An escape that arrived with `out`, held for `escape-time`.
    fn held_escape(meta: bool, out: &Output<'_>) -> State {
        State::Esc {
            meta,
            due: out.now + out.keys.escape_time(),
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
        } else if byte.is_ascii() || self.table == Table::Prefix {
            self.emit(char_key(char::from(byte), meta), out);
        } else {
            self.dropped(out);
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
            ESC => self.state = Self::held_escape(true, out),
            _ if out.keys.is_prefix(byte) => self.abort(byte, out),
            _ if meta => self.skip_character(byte, out),
            _ => self.character(byte, true, out),
        }
    }

    fn skip_character(&mut self, byte: u8, out: &mut Output<'_>) {
        if let Some(need) = utf8_need(byte) {
            self.state = State::Skip { need };
        } else {
            self.dropped(out);
        }
    }

    fn csi(&mut self, mut params: Vec<u8>, meta: bool, byte: u8, out: &mut Output<'_>) {
        if byte < 0x20 {
            self.abort(byte, out);
            return;
        }
        if (0x40..=0x7E).contains(&byte) {
            if out.keys.mouse() && params.first() == Some(&b'<') && matches!(byte, b'M' | b'm') {
                self.typed = None;
                if let Some(event) = decode_sgr(&params, byte) {
                    out.mouse(event);
                }
                return;
            }
            if out.keys.focus_events() && params.is_empty() && matches!(byte, b'I' | b'O') {
                self.typed = None;
                out.focus(byte == b'I');
                return;
            }
            match csi_key(&params, byte, meta) {
                Some(key) => self.emit(key, out),
                None => self.dropped(out),
            }
            return;
        }
        params.push(byte);
        let limit = if params.first() == Some(&b'<') {
            MAX_MOUSE_LEN
        } else {
            MAX_CSI_LEN
        };
        if params.len() < limit {
            self.state = State::Csi { params, meta };
        } else {
            self.dropped(out);
        }
    }

    fn ss3(&mut self, meta: bool, byte: u8, out: &mut Output<'_>) {
        if byte < 0x20 {
            self.abort(byte, out);
        } else if let Some(code) = lookup(FINAL_KEYS, &byte) {
            self.emit(with_meta(code, Mods::default(), meta), out);
        } else {
            self.dropped(out);
        }
    }

    fn skip(&mut self, need: usize, byte: u8, out: &mut Output<'_>) {
        if byte & 0xC0 != 0x80 {
            self.abort(byte, out);
        } else if need > 1 {
            self.state = State::Skip { need: need - 1 };
        } else {
            self.dropped(out);
        }
    }

    fn utf8(&mut self, mut buf: Vec<u8>, need: usize, meta: bool, byte: u8, out: &mut Output<'_>) {
        if byte & 0xC0 != 0x80 {
            self.abort(byte, out);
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
            self.emit(char_key(c, meta), out);
        } else {
            self.dropped(out);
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
