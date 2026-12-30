//! Splits a client's raw input into bytes for the pane, keys typed after the
//! prefix or bound at the root, mouse events and focus reports, and pastes,
//! which reach the pane whole. What takes the keys, a [`Taker`], is said
//! before each of them is decoded.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use super::mouse::decode_sgr;
use super::paste::{Bracket, PASTE_END, PASTE_IDLE, PASTE_START};
use super::{InputAction, Key, KeyCode, Mods, Taker};
use crate::bindings::{KeyTable, TableId};

mod output;
mod sequence;

use output::Output;
pub(super) use sequence::{ESC, FINAL_KEYS, TILDE_KEYS};
use sequence::{byte_code, char_key, csi_key, lookup, utf8_need, with_meta};

/// Most parameter bytes a control sequence may carry before it is abandoned.
const MAX_CSI_LEN: usize = 16;

/// Most parameter bytes of an SGR mouse report, whose coordinates grow with
/// the terminal.
const MAX_MOUSE_LEN: usize = 32;

/// Most bytes [`PrefixDecoder::pending_len`] counts, whatever the input. It
/// counts a key's bytes twice, as typed and as parameters, and neither can
/// outgrow the longest control sequence held, [`MAX_MOUSE_LEN`] parameter
/// bytes, plus a few bytes of introducer.
pub(crate) const MAX_PENDING: usize = 2 * MAX_MOUSE_LEN + 8;

/// How long a key left part way is held at least, so that the rest of it,
/// arriving in a read of its own, is not mistaken for new input.
const MIN_PARTIAL_HOLD: Duration = Duration::from_millis(1);

/// Where the decoder is within a key.
#[derive(Debug, Default)]
enum State {
    /// Between keys.
    #[default]
    Normal,
    /// The next key is looked up in the decoder's table: the prefix was
    /// seen, or the client was switched into a key table.
    AwaitKey,
    /// An escape after the prefix. `meta` when it followed another escape,
    /// which is how terminals that send Meta as an escape prefix send it.
    /// Nothing more by `due` makes it a key of its own.
    Esc { meta: bool, due: Instant },
    /// Inside `ESC [`, holding the parameter bytes so far. With none, and
    /// not `meta`, it is Alt-[ if nothing follows.
    Csi { params: Vec<u8>, meta: bool },
    /// Inside `ESC O`. If not `meta`, it is Alt-O if nothing follows.
    Ss3 { meta: bool },
    /// Inside a multi-byte character: the bytes so far and how many remain.
    Utf8 {
        buf: Vec<u8>,
        need: usize,
        meta: bool,
    },
    /// Inside a multi-byte character that is not a key: how many bytes remain.
    Skip { need: usize },
    /// A repeatable key was typed in `table`; keys typed until `until` are
    /// looked up in it again.
    Repeat { until: Instant, table: TableId },
    /// Inside a bracketed paste: every byte goes to the pane; `end` is how
    /// much of the end bracket has been seen.
    Paste { end: Bracket },
}

impl State {
    /// The key the bytes held are when nothing follows them. A sequence
    /// begun after another Escape is none: that Escape was typed first, so
    /// the sequence is not a key pressed with Alt.
    fn key_alone(&self) -> Option<Key> {
        match self {
            State::Esc { meta, .. } => Some(with_meta(KeyCode::Escape, Mods::default(), *meta)),
            State::Csi {
                params,
                meta: false,
            } if params.is_empty() => Some(char_key('[', true)),
            State::Ss3 { meta: false } => Some(char_key('O', true)),
            _ => None,
        }
    }
}

/// What the key being decoded cut into: a key table or repeat mode, which a
/// report other than a press leaves pending, or the going of what took the
/// keys when it began.
#[derive(Debug, Clone, Copy)]
enum Pending {
    /// The next key is looked up in this table.
    Key(TableId),
    /// A repeatable key was typed in `table`; keys typed until `until` are
    /// looked up in it again.
    Repeat { until: Instant, table: TableId },
    /// What took the keys when the key began went away part way through
    /// it, or a reset forgot the prefix before it, so it ends without an
    /// action, its rest swallowed too.
    Swallowed,
}

/// Decodes one client's input. Terminals deliver keys in arbitrary chunks, so
/// a key may start in one read and end in the next.
#[derive(Debug)]
pub(crate) struct PrefixDecoder {
    state: State,
    /// The table the key being decoded is looked up in.
    table: TableId,
    /// The table a key typed without the prefix is looked up in: the root
    /// table, or copy mode's while the client's pane is in copy mode. Bytes
    /// that are not a key bound there reach the pane only from the root
    /// table; any other base drops them.
    base: TableId,
    /// The base table the latest finished key was read under, which
    /// [`PrefixDecoder::set_base`] may have put another in place of since.
    key_base: TableId,
    /// The base table to take once the decoder is between sequences: no
    /// key begun in the base table is being decoded, and no start bracket
    /// whose bytes were read as they came is in progress (see
    /// [`PrefixDecoder::reads_start`]). Until then every byte is read in the
    /// table the sequence began in, so the pane never gets part of one.
    next_base: Option<TableId>,
    /// The table the client was switched into while it was owed bytes of a
    /// start bracket, and how many of the bytes held were typed since. It is
    /// entered once the bytes typed before the switch are decoded or
    /// forgotten; a reset forgets it.
    next_table: Option<(TableId, usize)>,
    /// When a key that stopped part way is given up on, the held rest of a
    /// start bracket that is owed is given back, or a paste that went quiet
    /// is over.
    partial_due: Option<Instant>,
    /// When the latest bytes decoded arrived, which is when whatever the
    /// decoder holds of them was typed.
    fed_at: Option<Instant>,
    /// How much of a paste's start bracket the latest input bytes spell,
    /// whether they were decoded, forwarded or flushed.
    paste_start: Bracket,
    /// Whether the part of a start bracket seen so far was held as a key
    /// typed after the prefix that a reset then forgot or that was given up
    /// on, as a key swallowed because what took the keys when it began went
    /// away, or from the byte `owed_from` names, so the pane has not had it
    /// yet. It lasts while the bytes after it carry the bracket on.
    start_held: bool,
    /// Where in the bracket the bytes held with `start_held` begin, when
    /// those before them ended as a key, went to what covered the pane or
    /// were forgotten with it: the bytes from there are decoded as if typed
    /// then if the bracket does not complete.
    owed_from: Option<usize>,
    /// The bytes of a key typed in repeat mode or without the prefix, kept so
    /// that a key that is not a binding can still reach the pane as it was
    /// typed, except that DEL has taken the place of the erase byte.
    typed: Option<Vec<u8>>,
    /// What the key being decoded cut into.
    pending: Option<Pending>,
    /// Bytes to decode before the next of the client's input: one that cut a
    /// key short, or those of a start bracket that did not complete.
    replay: VecDeque<u8>,
    /// The reports the client's terminal may send, whatever the key table
    /// says.
    expects: Reports,
    /// The byte that is the Backspace key besides DEL: see
    /// [`PrefixDecoder::set_erase`].
    erase: Option<u8>,
    /// When each read arrived whose bytes the decoder holds undecided, as
    /// they may be a report's: they turn out typed or not with the rest.
    undecided: Vec<Instant>,
    /// Whether the latest byte decoded ended a mouse or focus report.
    reported: bool,
    /// What takes the keys.
    taker: Taker,
    /// What took the keys when the key being decoded began, or, while the
    /// key after the prefix is awaited, when the prefix was pressed, unless [`PrefixDecoder::hand_on`] gave the key
    /// to what took them next. The key is its own: if it goes before the key
    /// ends, the rest of the key is swallowed.
    begun: Taker,
    /// How many times a byte was looked at: once for each byte decoded and
    /// once for each byte of a read searched for a paste.
    #[cfg(test)]
    examined: std::cell::Cell<usize>,
}

/// The reports a client's terminal may send, whatever the key table says.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Reports {
    /// Mouse reports: see [`PrefixDecoder::expect_mouse`].
    pub(crate) mouse: bool,
    /// Focus reports: see [`PrefixDecoder::expect_focus`].
    pub(crate) focus: bool,
}

impl Reports {
    /// Whether it may send reports of either kind.
    pub(crate) fn any(self) -> bool {
        self.mouse || self.focus
    }
}

/// What a client did in one step of decoding besides its actions.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Activity {
    /// Whether the prefix was pressed. A bare prefix yields no action until
    /// the key after it, yet it is a key typed.
    pub(crate) prefix_pressed: bool,
    /// Whether the client used its input: it pressed the prefix, finished a
    /// key (bound or not), made a mouse press that was swallowed as an
    /// unbound key is, or its input decoded to an action that
    /// [`InputAction::is_use`] accepts. Bytes held undecided are no use
    /// until they decode to one, in a later read or when their deadline
    /// passes, so a focus report or pointer motion split across reads is
    /// never taken for one.
    pub(crate) used: bool,
}

/// What a step is decoded under, which may change between any two.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Under {
    /// The table keys typed without the prefix are looked up in: the root
    /// table, or copy mode's.
    pub(crate) base: TableId,
    /// What takes the keys.
    pub(crate) taker: Taker,
}

/// What one step of decoding came to.
#[derive(Debug)]
pub(crate) struct Decoded {
    /// What the client's input asks for, in order: one action, or typing
    /// for a live pane and the action that ended it.
    pub(crate) actions: Vec<InputAction>,
    /// How many bytes of the read it took.
    pub(crate) used: usize,
    /// When the bytes `actions` came from arrived: the read's arrival, or,
    /// for a key given up on at its deadline, the arrival of the read that
    /// left it held.
    pub(crate) typed_at: Instant,
    /// When each read arrived that this step shows to have typed something,
    /// in order: a key or a part of one, the prefix or a paste, whether or
    /// not an action came of it, but no mouse or focus report. Bytes held of
    /// a key are not known to be typed until it ends.
    pub(crate) typed: Vec<Instant>,
    /// What else the client did.
    pub(crate) activity: Activity,
    /// Whether the read is decoded to its end, with nothing given back
    /// still to be decoded.
    pub(crate) done: bool,
}

impl Default for PrefixDecoder {
    /// A decoder between keys, whose base table is the root table.
    fn default() -> PrefixDecoder {
        PrefixDecoder {
            state: State::default(),
            table: TableId::default(),
            base: TableId::ROOT,
            key_base: TableId::ROOT,
            next_base: None,
            next_table: None,
            partial_due: None,
            fed_at: None,
            paste_start: Bracket::default(),
            start_held: false,
            owed_from: None,
            typed: None,
            pending: None,
            replay: VecDeque::new(),
            expects: Reports::default(),
            erase: None,
            undecided: Vec::new(),
            reported: false,
            taker: Taker::default(),
            begun: Taker::default(),
            #[cfg(test)]
            examined: std::cell::Cell::new(0),
        }
    }
}

impl PrefixDecoder {
    /// Decodes all of `bytes`, one [`PrefixDecoder::decode_next`] after
    /// another, as if each key ran and changed nothing but the repeat window
    /// it opens.
    #[cfg(test)]
    pub(crate) fn feed(&mut self, bytes: &[u8], now: Instant, keys: &KeyTable) -> Vec<InputAction> {
        let mut actions = Vec::new();
        let mut rest = bytes;
        loop {
            let step = self.decode_next(rest, now, keys, self.under());
            self.keys_ran(&step.actions, now, keys);
            actions.extend(step.actions);
            if step.done {
                return actions;
            }
            rest = &rest[step.used..];
        }
    }

    /// What the last step was decoded under, or what a test has set since.
    #[cfg(test)]
    pub(super) fn under(&self) -> Under {
        Under {
            base: self.next_base.unwrap_or(self.base),
            taker: self.taker,
        }
    }

    /// Notes that every key of `actions` ran at `now`, as
    /// [`PrefixDecoder::key_ran`] does.
    #[cfg(test)]
    pub(crate) fn keys_ran(&mut self, actions: &[InputAction], now: Instant, keys: &KeyTable) {
        for action in actions {
            if let InputAction::Key { key, table } = action {
                self.key_ran(key, *table, now, keys);
            }
        }
    }

    /// Decodes `bytes`, which arrived at `now`, by `keys` and under `under`
    /// (see [`PrefixDecoder::set_base`] and [`PrefixDecoder::set_taker`] for
    /// what a change of it does to a key in progress), up to and including the
    /// first action they come to, so that the caller can act on it before the
    /// rest is decoded: acting may switch the table with
    /// [`PrefixDecoder::switch_table`], change the base table, or change what
    /// takes the keys. The caller calls again with the bytes not used until
    /// the read is done, having said after each call which keys ran
    /// ([`PrefixDecoder::key_ran`]).
    ///
    /// A run of bytes forwarded to a live pane is one action however long,
    /// while a taker that can be gone after one key is given one key's bytes;
    /// a paste is never split, nor parted from the typing just before it. A
    /// key left part way whose deadline had passed by `now` is a step of its
    /// own, which uses none of `bytes`, so the result does not depend on
    /// whether the deadline was handled first; a repeat that ran out and a
    /// paste that went quiet for [`PASTE_IDLE`] are over too. Its actions
    /// were typed when the bytes they came from arrived, not at `now`.
    ///
    /// Every byte is decoded into keys, whatever `keys` say, once mouse or
    /// focus reports are expected ([`PrefixDecoder::expect_mouse`],
    /// [`PrefixDecoder::expect_focus`]), while the client's terminal has an
    /// erase byte other than DEL ([`PrefixDecoder::set_erase`]), and while
    /// anything but a live pane takes them: that is then given only whole keys
    /// and whole characters, and never part of a paste, however the input is
    /// split across reads.
    pub(crate) fn decode_next(
        &mut self,
        bytes: &[u8],
        now: Instant,
        keys: &KeyTable,
        under: Under,
    ) -> Decoded {
        self.set_base(under.base);
        self.set_taker(under.taker);
        self.take_next_base();
        let decodes_all = keys.decodes_all()
            || self.expects.any()
            || self.erase.is_some()
            || self.taker.decodes_all();
        let mut out = Output::new(keys, now, decodes_all);
        let held_at = self.fed_at.unwrap_or(now);
        let mut typed = Vec::new();
        self.expire_into(&mut out);
        self.note_typed(&mut typed);
        let typed_at = if out.is_empty() { now } else { held_at };
        let mut used = 0;
        let mut stepped = false;
        while !self.ends_step(&out) {
            let Some(byte) = self.next_byte(bytes, &mut used) else {
                break;
            };
            if self.undecided.last() != Some(&now) {
                self.undecided.push(now);
            }
            self.decode_byte(byte, &mut out);
            self.note_typed(&mut typed);
            stepped = true;
        }
        if stepped {
            self.fed_at = Some(now);
            self.settle(&mut out);
        }
        let mut activity = out.activity;
        let actions = out.finish();
        activity.used |= actions.iter().any(InputAction::is_use);
        Decoded {
            actions,
            used,
            typed_at,
            typed,
            activity,
            done: used == bytes.len() && self.replay.is_empty(),
        }
    }

    /// Adds to `typed` when the bytes that were undecided arrived, unless
    /// they still are or were a report's.
    fn note_typed(&mut self, typed: &mut Vec<Instant>) {
        let is_report = std::mem::take(&mut self.reported);
        if self.is_inside_key() || self.owed_from.is_some() {
            return;
        }
        for at in self.undecided.drain(..) {
            if !is_report && typed.last() != Some(&at) {
                typed.push(at);
            }
        }
    }

    /// Whether what `out` holds ends the step: an action was decoded, or
    /// bytes typed for a taker that is given one key at a time, and it is
    /// not the typing just before a paste still being read.
    fn ends_step(&self, out: &Output<'_>) -> bool {
        let given_one = self.taker.one_at_a_time() && !out.forward.is_empty();
        (out.acted() || given_one) && !matches!(self.state, State::Paste { .. })
    }

    /// The next byte to decode: one to replay, else the one after the first
    /// `used` of `bytes`, which it then counts. The held rest of a start
    /// bracket that is owed, which that byte does not carry on between keys,
    /// is given back first, so that the byte is read in the state the
    /// bytes given back leave. A table that waited for the bytes typed before
    /// the switch to it is entered first, once only bytes typed since are
    /// left to replay.
    fn next_byte(&mut self, bytes: &[u8], used: &mut usize) -> Option<u8> {
        self.take_next_table();
        if let Some(byte) = self.replay.pop_front() {
            return Some(byte);
        }
        let byte = *bytes.get(*used)?;
        let holds_on =
            matches!(self.state, State::Normal) && self.paste_start.extends(PASTE_START, byte);
        if self.owed_from.is_some() && !holds_on {
            self.release_owed();
            self.take_next_table();
            if let Some(held) = self.replay.pop_front() {
                return Some(held);
            }
        }
        *used += 1;
        if let Some((_, held_since)) = &mut self.next_table {
            *held_since += 1;
        }
        Some(byte)
    }

    /// Says what takes the keys from the next one decoded on. A key begun
    /// while something on the client's screen took the keys belongs to it:
    /// if that has gone (a resize or a timeout closed it, or another box
    /// took its place) while the key is part way, the rest of the key is
    /// swallowed, and given up on `escape-time` after its last byte. A
    /// prefix typed into a box that is not a tree is forgotten with it, and
    /// so is the rest of a chord typed there. A chord typed under a tree,
    /// which lets chords pass, goes on, and so does one pressed after the
    /// action that ended a box, which [`PrefixDecoder::hand_on`] gave to
    /// what came after. The held rest of a start bracket that something on
    /// the client's screen is owed is forgotten with it, unless the bracket
    /// completes. A repeat window and a paste are left alone.
    pub(super) fn set_taker(&mut self, taker: Taker) {
        let before = std::mem::replace(&mut self.taker, taker);
        if before.covers_pane() && before != taker {
            self.forget_owed();
        }
        let begun = std::mem::take(&mut self.begun);
        if !begun.covers_pane() || begun == taker {
            self.begun = begun;
            return;
        }
        match self.state {
            State::AwaitKey if begun.takes_chords() => {
                self.state = State::Normal;
                self.table = self.base;
            }
            State::Esc { .. }
            | State::Csi { .. }
            | State::Ss3 { .. }
            | State::Utf8 { .. }
            | State::Skip { .. }
                if begun.takes_chords() || self.table == self.base =>
            {
                self.typed = None;
                self.pending = Some(Pending::Swallowed);
            }
            _ => {}
        }
    }

    /// Hands what the decoder holds part way to `taker`, which takes the
    /// keys now that an action of the step just decoded ended what took
    /// them before: those bytes came after that action, so a prefix pressed
    /// among them belongs to what came after it.
    pub(crate) fn hand_on(&mut self, taker: Taker) {
        self.begun = taker;
    }

    /// Has every byte from now on decoded, and mouse reports read as events,
    /// also under a key table with the mouse off: the client's terminal is
    /// being asked to report the mouse. Nothing undoes it, a reset or a
    /// switch of table included: reports the terminal sent before it heard
    /// that it was to stop are still on their way, and must not be typed.
    pub(crate) fn expect_mouse(&mut self) {
        self.expects.mouse = true;
    }

    /// Has every byte from now on decoded, and focus reports read as events,
    /// also under a key table with `focus-events` off: the client's terminal
    /// is being asked to report its focus. Nothing undoes it, for the reason
    /// [`PrefixDecoder::expect_mouse`] gives.
    pub(crate) fn expect_focus(&mut self) {
        self.expects.focus = true;
    }

    /// Has `erase`, the erase character of the client's terminal, read as the
    /// Backspace key: typed alone it is `BSpace`, after an Escape `M-BSpace`,
    /// and the pane is given DEL for it. DEL is Backspace whatever `erase` is.
    /// A byte that is no key of its own, or that stands for a character
    /// turned off, changes nothing.
    pub(crate) fn set_erase(&mut self, erase: u8) {
        let mapped =
            erase.is_ascii() && ![flummux_pty::ERASE, flummux_pty::DISABLED].contains(&erase);
        self.erase = mapped.then_some(erase);
    }

    /// Puts DEL in place of the erase byte, the last byte typed of the key
    /// being decoded, if its bytes are kept.
    fn type_erase(&mut self) {
        if let Some(last) = self.typed.as_mut().and_then(|typed| typed.last_mut()) {
            *last = flummux_pty::ERASE;
        }
    }

    /// Notes that `key`, just decoded for `table`, is run at `now`: a key
    /// that repeats, typed after the prefix or in another key table, then
    /// opens its repeat window, or opens it again. A key that something on
    /// the client's screen took does not run, and opens none. The caller says
    /// so before it runs the key, since a switch of table ends the window.
    pub(crate) fn key_ran(&mut self, key: &Key, table: TableId, now: Instant, keys: &KeyTable) {
        if table != self.key_base && keys.repeats(table, key) {
            self.state = State::Repeat {
                until: now + keys.repeat_time(),
                table,
            };
        }
    }

    /// How many times the decoder looked at a byte: once for each byte it
    /// decoded and once for each byte of a read searched for a paste.
    #[cfg(test)]
    pub(crate) fn examined(&self) -> usize {
        self.examined.get()
    }

    /// Whether `bytes`, about to be decoded, hold or continue a bracketed
    /// paste: the decoder is inside one, or `bytes` hold a start bracket.
    pub(crate) fn holds_paste(&self, bytes: &[u8]) -> bool {
        #[cfg(test)]
        self.examined.set(self.examined.get() + bytes.len());
        matches!(self.state, State::Paste { .. })
            || bytes
                .windows(PASTE_START.len())
                .any(|window| window == PASTE_START)
    }

    /// Sets when what a read left part way is given up on. A key is given
    /// `escape-time`, as in tmux, whatever table it is looked up in. The
    /// bytes of a root key, or of one typed in the repeat window, reach the
    /// pane unless it is a binding: forwarding the start of an escape
    /// sequence at once would let the rest of it, in the next read, be
    /// decoded as keys of its own and fire a binding. A key typed after the
    /// prefix ends then too, as the key it is alone or swallowed (see
    /// [`PrefixDecoder::give_up`]), so that it does not take what is typed
    /// next for the rest of it. A paste is given [`PASTE_IDLE`] from its
    /// latest read, and the held rest of a start bracket that is owed is
    /// given `escape-time` too.
    fn settle(&mut self, out: &mut Output<'_>) {
        let due = out.now + out.keys.escape_time().max(MIN_PARTIAL_HOLD);
        self.partial_due = match self.state {
            State::Paste { .. } => Some(out.now + PASTE_IDLE),
            State::Csi { .. } | State::Ss3 { .. } | State::Utf8 { .. } | State::Skip { .. } => {
                Some(due)
            }
            _ => self.owed_from.map(|_| due),
        };
    }

    /// Makes `base` the table keys typed without the prefix are looked up
    /// in from the next sequence on. A key in progress keeps the table it
    /// began in, and so does a start bracket whose bytes were read as they
    /// came: begun under the root table, it reaches the pane whole, typed
    /// and then pasted, and the first byte that does not carry it on is
    /// read in `base`.
    pub(super) fn set_base(&mut self, base: TableId) {
        let in_base_key = self.typed.is_some() && self.table == self.base;
        if base != self.base && (in_base_key || self.reads_start()) {
            self.next_base = Some(base);
        } else {
            self.base = base;
            self.next_base = None;
        }
    }

    /// Whether a start bracket is in progress whose bytes so far were read
    /// as they came, forwarded under the root table or read as keys under
    /// another base, rather than held. A held bracket is not: its bytes
    /// reached nothing yet, and go whole to the pane as a paste, or whole
    /// to whichever base is in force when they are given back.
    fn reads_start(&self) -> bool {
        self.paste_start.started() && !self.start_held
    }

    /// Takes the base table [`PrefixDecoder::set_base`] put off, once the
    /// decoder is between sequences.
    fn take_next_base(&mut self) {
        if !self.reads_start() {
            self.take_next_base_after_key();
        }
    }

    /// Takes the base table [`PrefixDecoder::set_base`] put off, once no
    /// key is being decoded, whatever start bracket the next byte begins.
    fn take_next_base_after_key(&mut self) {
        if self.typed.is_none()
            && let Some(base) = self.next_base.take()
        {
            self.base = base;
        }
    }

    /// Whether the input decoded so far ends inside a key, one typed after
    /// the prefix included: the rest of it, or its deadline, is still to
    /// come. A prefix or a repeat window waiting for its next key is none.
    pub(crate) fn is_inside_key(&self) -> bool {
        match self.state {
            State::Esc { .. }
            | State::Csi { .. }
            | State::Ss3 { .. }
            | State::Utf8 { .. }
            | State::Skip { .. } => true,
            State::Normal | State::AwaitKey | State::Repeat { .. } | State::Paste { .. } => false,
        }
    }

    /// How many input bytes the decoder holds: those typed of a key in
    /// progress, a control sequence's parameters, a character's bytes so far
    /// and those to replay. The `keys` fuzz target checks it stays within [`MAX_PENDING`].
    pub(crate) fn pending_len(&self) -> usize {
        let held = match &self.state {
            State::Csi { params, .. } => params.len(),
            State::Utf8 { buf, .. } => buf.len(),
            _ => 0,
        };
        self.typed.as_ref().map_or(0, Vec::len) + held + self.replay.len()
    }

    /// When a held Escape, `ESC [` or `ESC O` becomes a key, any other key
    /// that stopped part way is given up on, the held rest of a start bracket
    /// is decoded as typed, or a quiet paste is over, if any is waiting.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        match self.state {
            State::Esc { due, .. } => Some(due),
            State::Csi { .. }
            | State::Ss3 { .. }
            | State::Utf8 { .. }
            | State::Skip { .. }
            | State::Paste { .. } => self.partial_due,
            State::Normal if self.owed_from.is_some() => self.partial_due,
            _ => None,
        }
    }

    /// What comes of the deadlines that have passed by `now`, with no input
    /// after them.
    #[cfg(test)]
    pub(crate) fn expire(&mut self, now: Instant, keys: &KeyTable) -> Vec<InputAction> {
        self.feed(&[], now, keys)
    }

    /// Ends what was held until a deadline that has passed by the time of
    /// `out`. A key left part way is given up on (see
    /// [`PrefixDecoder::give_up`]), and the held rest of a start bracket that
    /// is owed is given back to be decoded as if typed then. A paste that
    /// went quiet that long is over, and input after it is decoded again.
    fn expire_into(&mut self, out: &mut Output<'_>) {
        if self.deadline().is_none_or(|due| out.now < due) {
            return;
        }
        self.partial_due = None;
        match std::mem::take(&mut self.state) {
            State::Paste { .. } => {
                tracing::debug!(
                    idle = ?PASTE_IDLE,
                    "a paste had no end bracket in time; decoding keys again"
                );
            }
            State::Normal => self.release_owed(),
            state => self.give_up(&state, out),
        }
        out.flush();
        self.take_next_base();
    }

    /// Ends a key left part way in `state` that nothing carried on in time.
    /// An Escape, `ESC [` or `ESC O` alone is a key of its own. Anything else
    /// is forwarded as typed if it is a root or repeat key, as
    /// [`PrefixDecoder::give_back`] allows, and swallowed if it was typed
    /// after the prefix or its taker has gone. If the pane was given none of
    /// a start bracket the key began, the rest of the bracket is held, unless
    /// a copy-mode base dropped a sequence cut off past its `ESC [` while
    /// nothing covered the pane: its bytes were read as keys there.
    fn give_up(&mut self, state: &State, out: &mut Output<'_>) {
        let unforwarded = if let Some(key) = state.key_alone() {
            self.emit(key, out);
            out.forward.is_empty()
        } else {
            let swallowed = self.typed.is_none();
            self.dropped(out);
            swallowed
        };
        self.hold_rest_of_start(unforwarded);
    }

    /// Holds the rest of the start bracket begun by a key just given up on,
    /// if it began one and the pane has not had its bytes: the key was not
    /// forwarded (`unforwarded`: it ended as a key, or was swallowed), or
    /// something covers the pane and took them. The pane must get a bracket
    /// whole, so the rest is held until it completes or fails.
    fn hold_rest_of_start(&mut self, unforwarded: bool) {
        if self.paste_start.started() && (unforwarded || self.taker.covers_pane()) {
            self.hold_start_from(self.paste_start.seen());
        }
    }

    /// Holds the bytes of the start bracket in progress from its `from`th
    /// on, which are owed to whatever takes the keys if it does not complete.
    fn hold_start_from(&mut self, from: usize) {
        self.start_held = true;
        self.owed_from = Some(from);
    }

    /// Forgets a half-typed key and any repeat in progress, returning the
    /// bytes typed of a key that never finished: they are the pane's input. A
    /// paste in progress, and a start bracket partly seen, survive it: the
    /// rest of the paste is still the pane's input. A start bracket held as a
    /// key after the prefix stays held until it completes, when the pane is
    /// given all of it, or turns out to be a key, which is forgotten. One
    /// whose rest is owed stays held, to be decoded as typed if the bracket
    /// does not complete by the deadline it had, which the reset keeps. Bytes
    /// to replay are kept too: they come after the key that asked for the
    /// reset. A table that waited for the owed bytes is forgotten. Mouse and
    /// focus reports are still expected if they were, and a key that may yet
    /// be one is then not forgotten but held for its rest, which would be
    /// typed without its start. The erase byte is kept: it is the terminal's.
    pub(crate) fn reset(&mut self) -> Vec<InputAction> {
        let base = self.base;
        let kept_report = self.take_possible_report();
        let typed = self.typed.take().filter(|typed| !typed.is_empty());
        let start_held = self.start_held
            || (typed.is_none()
                && self.paste_start.started()
                && matches!(self.state, State::Esc { .. } | State::Csi { .. }));
        let kept = match std::mem::take(&mut self.state) {
            paste @ State::Paste { .. } => PrefixDecoder {
                state: paste,
                ..PrefixDecoder::default()
            },
            _ => kept_report.unwrap_or_default(),
        };
        *self = PrefixDecoder {
            base,
            taker: self.taker,
            next_base: self.next_base,
            partial_due: self.partial_due,
            replay: std::mem::take(&mut self.replay),
            expects: self.expects,
            erase: self.erase,
            undecided: std::mem::take(&mut self.undecided),
            paste_start: self.paste_start,
            start_held,
            owed_from: self.owed_from.filter(|_| start_held),
            #[cfg(test)]
            examined: std::mem::take(&mut self.examined),
            ..kept
        };
        let mut bytes = Vec::new();
        if let Some(typed) = typed {
            self.give_back(typed, &mut bytes);
        }
        self.take_next_base();
        (!bytes.is_empty())
            .then_some(InputAction::Forward(bytes))
            .into_iter()
            .collect()
    }

    /// Takes a sequence that stopped part way and may be a mouse or focus
    /// report out of the decoder, if reports are expected and it holds one: a
    /// decoder that holds the sequence alone, as a key of the base table,
    /// without the prefix or repeat window it cut into. If it was typed after
    /// the prefix and turns out to be a key, it is swallowed.
    fn take_possible_report(&mut self) -> Option<PrefixDecoder> {
        let may_be_report = match &self.state {
            State::Esc { .. } => true,
            State::Csi { params, .. } => params.is_empty() || params.starts_with(b"<"),
            _ => false,
        };
        (self.expects.any() && may_be_report).then(|| {
            let typed = self.typed.take();
            PrefixDecoder {
                state: std::mem::take(&mut self.state),
                table: self.base,
                pending: typed.is_none().then_some(Pending::Swallowed),
                typed,
                fed_at: self.fed_at,
                begun: self.begun,
                ..PrefixDecoder::default()
            }
        })
    }

    /// Makes the next key typed be looked up in `table`, as after the prefix
    /// for the prefix table, until it is typed or, for a table whose key
    /// repeats, `repeat-time` after the last of them. The base table (see
    /// [`PrefixDecoder::set_base`]) is where keys are looked up between
    /// keys, and switching to the root table returns to it. A paste in
    /// progress is left alone. Held bytes of a start bracket that are owed
    /// were typed before the switch, so a table other than the root waits
    /// until they are decoded or forgotten.
    /// A key that asked for the switch has ended by now. A command from
    /// elsewhere may come while one is half typed: it is dropped, unless
    /// [`PrefixDecoder::reset`] holds it as a possible mouse or focus report,
    /// which then leaves `table` waiting as one typed after the switch does.
    pub(crate) fn switch_table(&mut self, table: TableId) {
        if matches!(self.state, State::Paste { .. }) {
            return;
        }
        drop(self.reset());
        if table != TableId::ROOT {
            if self.owes_bytes() {
                self.next_table = Some((table, 0));
                return;
            }
            self.table = table;
            if self.is_inside_key() {
                self.typed = None;
                self.pending = Some(Pending::Key(table));
            } else {
                self.state = State::AwaitKey;
            }
        }
    }

    /// Enters the table that [`PrefixDecoder::switch_table`] put off, once
    /// the bytes held when it was called are decoded or forgotten: those still
    /// to replay were typed since. A paste begun by then ends the table.
    fn take_next_table(&mut self) {
        if self.owed_from.is_none()
            && let Some((table, _)) = self
                .next_table
                .take_if(|(_, held_since)| self.replay.len() <= *held_since)
        {
            self.switch_table(table);
        }
    }

    /// Decodes `byte`, the next byte of the client's input, then takes a
    /// base table put off until the decoder is between sequences.
    fn decode_byte(&mut self, byte: u8, out: &mut Output<'_>) {
        #[cfg(test)]
        self.examined.set(self.examined.get() + 1);
        self.step(byte, out);
        self.take_next_base();
    }

    /// Decodes `byte` in the state the bytes before it left.
    fn step(&mut self, byte: u8, out: &mut Output<'_>) {
        let state = std::mem::take(&mut self.state);
        if !matches!(state, State::Paste { .. }) && self.watch_paste_start(&state, byte, out) {
            return;
        }
        if let (Some(typed), false) = (&mut self.typed, matches!(state, State::Repeat { .. })) {
            typed.push(byte);
        }
        match state {
            State::Normal => self.normal(byte, out),
            State::AwaitKey => self.after_prefix(byte, out),
            State::Esc { meta, .. } => self.esc(meta, byte, out),
            State::Csi { params, meta } => self.csi(params, meta, byte, out),
            State::Ss3 { meta } => self.ss3(meta, byte, out),
            State::Utf8 { buf, need, meta } => self.utf8(buf, need, meta, byte, out),
            State::Skip { need } => self.skip(need, byte, out),
            State::Repeat { until, table } => self.repeat(until, table, byte, out),
            State::Paste { end } => self.paste(end, byte, out),
        }
    }

    /// Follows a paste's start bracket over `byte`, a raw input byte seen in
    /// `state` outside a paste, before it is decoded, so that a prefix byte
    /// that closes the bracket starts the paste instead. Returns whether
    /// `byte` was used up: it started a paste, or it carries on a bracket
    /// whose earlier bytes were already forwarded, flushed or held, so it is
    /// not decoded whatever the decoding mode, but forwarded, or held when its
    /// earlier bytes were or something covers the pane. A byte that breaks a
    /// bracket off begins a new sequence, read in the base table put off until
    /// then.
    fn watch_paste_start(&mut self, state: &State, byte: u8, out: &mut Output<'_>) -> bool {
        self.forget_keyed_start(state);
        let seen = self.paste_start.seen();
        let continues = self.paste_start.extends(PASTE_START, byte);
        if self.paste_start.advance(PASTE_START, byte) {
            self.begin_paste(state, seen, byte, out);
            true
        } else if continues && matches!(state, State::Normal) {
            if !self.start_held && self.taker.covers_pane() {
                self.hold_start_from(seen);
            }
            if !self.start_held {
                out.forward.push(byte);
            }
            true
        } else {
            self.start_held &= continues;
            if !continues {
                self.take_next_base_after_key();
            }
            false
        }
    }

    /// Forgets the start bracket in progress, between keys in `state`, if
    /// its bytes so far were read as keys of a base other than the root
    /// table: the pane has none of them, so the bytes after them are keys,
    /// not the rest of a bracket. Under the root table those bytes reached
    /// the pane, which is given the rest of the bracket.
    fn forget_keyed_start(&mut self, state: &State) {
        if matches!(state, State::Normal) && self.reads_start() && self.base != TableId::ROOT {
            self.paste_start = Bracket::default();
        }
    }

    /// Whether bytes of a start bracket are held that are given back if it
    /// does not complete. Just after a key that began one ended, none are yet.
    fn owes_bytes(&self) -> bool {
        self.owed_from
            .is_some_and(|from| from < self.paste_start.seen())
    }

    /// Forgets the bytes held of a start bracket that would be given back if
    /// it did not complete. The bracket stays held, so that it is still a
    /// paste if it does, and bytes that carry it on from here are owed.
    fn forget_owed(&mut self) {
        if let Some(from) = &mut self.owed_from {
            *from = self.paste_start.seen();
        }
    }

    /// Gives back the held bytes of a start bracket that did not complete:
    /// they are replayed as if typed now, each in the state the one before
    /// it left once acted on, so a prefix among them is followed by its key.
    /// The bracket's `ESC` is not among them, so they cannot begin a paste.
    fn release_owed(&mut self) {
        let seen = self.paste_start.seen();
        let from = self.owed_from.take().unwrap_or(seen);
        self.start_held = false;
        self.paste_start = Bracket::default();
        self.replay
            .extend(PASTE_START.get(from..seen).unwrap_or_default());
    }

    fn repeat(&mut self, until: Instant, table: TableId, byte: u8, out: &mut Output<'_>) {
        if out.now > until {
            self.normal(byte, out);
        } else if self.presses_prefix(byte, out) {
            self.press_prefix(out);
        } else {
            if byte == ESC {
                self.pending = Some(Pending::Repeat { until, table });
            }
            self.table = table;
            self.typed = Some(vec![byte]);
            self.begun = self.taker;
            self.prefix(byte, out);
        }
    }

    /// Whether `byte`, where a key may begin, is the prefix and not a key
    /// like any other to what takes the keys.
    fn presses_prefix(&self, byte: u8, out: &Output<'_>) -> bool {
        self.is_prefix(byte, out) && !self.taker.takes_prefix()
    }

    /// Whether `byte` is a prefix key, the erase byte being Backspace. An
    /// Escape is not taken for Backspace here, as it may begin another key.
    fn is_prefix(&self, byte: u8, out: &Output<'_>) -> bool {
        let erases = byte != ESC && self.erase == Some(byte);
        out.keys
            .is_prefix(if erases { flummux_pty::ERASE } else { byte })
    }

    /// A byte of a paste, which goes to the pane as pasted. The end
    /// bracket's last byte ends the paste.
    fn paste(&mut self, mut end: Bracket, byte: u8, out: &mut Output<'_>) {
        out.paste.push(byte);
        if end.advance(PASTE_END, byte) {
            out.flush();
        } else {
            self.state = State::Paste { end };
        }
    }

    /// `byte` completed a paste's start bracket while the decoder was in
    /// `interrupted`. The pane is given what it has not had of the bracket,
    /// and every byte from here to the end bracket goes to it, all of it as
    /// pasted.
    fn begin_paste(&mut self, interrupted: &State, seen: usize, byte: u8, out: &mut Output<'_>) {
        let bracket = self.start_bracket(interrupted, seen, byte, out);
        out.start_paste(bracket);
        self.table = TableId::ROOT;
        self.end_key();
        self.paste_start = Bracket::default();
        self.state = State::Paste {
            end: Bracket::default(),
        };
    }

    /// The bytes of the start bracket that `byte` completed, `seen` bytes
    /// into it, in `interrupted`, that the pane has not had as pasted. A
    /// whole bracket completes inside `ESC [`, because its `ESC` cuts short
    /// any key in progress: the bytes typed of that key go to the pane as
    /// typed, ahead of the bracket, or the bracket is held whole when none
    /// were kept, after the prefix. A bracket split by an `escape-time` flush
    /// completes between keys, its earlier bytes already forwarded or read
    /// as keys, unless they were held. Those forwarded in this read
    /// end the bytes forwarded so far, and are taken back to be pasted.
    fn start_bracket(
        &mut self,
        interrupted: &State,
        seen: usize,
        byte: u8,
        out: &mut Output<'_>,
    ) -> Vec<u8> {
        self.owed_from = None;
        let typed = self.typed.take();
        if std::mem::take(&mut self.start_held) {
            return PASTE_START.to_vec();
        }
        let mut bracket = match (interrupted, typed) {
            (State::Csi { .. }, None) => return PASTE_START.to_vec(),
            (State::Csi { .. }, Some(mut typed)) => {
                let bracket = typed.split_off(typed.len().saturating_sub(seen));
                self.give_back(typed, &mut out.forward);
                bracket
            }
            _ => out
                .forward
                .split_off(out.forward.len().saturating_sub(seen)),
        };
        bracket.push(byte);
        bracket
    }

    /// A finished key: a command key, or the bytes typed if the key is not
    /// one that fires and what takes the keys is not given every one as a
    /// key. After the prefix, only repeat mode keeps the bytes, and
    /// there a key that does not repeat falls through to the base table, as
    /// in tmux. A key of the base table that is not bound is typed text,
    /// whatever it decoded to, when the base is the root table, and is
    /// dropped under any other base. Every key finished here is a use of
    /// the client, bound or not, even one a copy-mode base drops. The erase
    /// byte of the client's terminal is the Backspace key here, and reaches
    /// the pane as DEL.
    fn emit(&mut self, mut key: Key, out: &mut Output<'_>) {
        if matches!(self.pending, Some(Pending::Swallowed)) {
            self.end_key();
            return;
        }
        out.activity.used = true;
        if self.erase.is_some_and(|erase| key.code == byte_code(erase)) {
            key.code = byte_code(flummux_pty::ERASE);
            self.type_erase();
        }
        let table = self.table;
        let base = self.base;
        self.key_base = base;
        let gives_keys = self.taker.gives_keys();
        let typed = self.end_key();
        if table == base {
            match typed {
                Some(typed) if !gives_keys && out.keys.get(base, &key).is_none() => {
                    self.give_back(typed, &mut out.forward);
                }
                _ => out.key(key, table),
            }
            return;
        }
        let repeats = out.keys.repeats(table, &key);
        match typed {
            Some(_) if !repeats && (gives_keys || out.keys.get(base, &key).is_some()) => {
                out.key(key, base);
            }
            Some(typed) if !repeats => self.give_back(typed, &mut out.forward),
            _ => out.key(key, table),
        }
    }

    /// A key that ended without being one: what was typed of it reaches the
    /// pane when it was typed in repeat mode or without the prefix, as
    /// [`PrefixDecoder::give_back`] allows.
    fn dropped(&mut self, out: &mut Output<'_>) {
        if let Some(typed) = self.end_key() {
            self.give_back(typed, &mut out.forward);
        }
    }

    /// A key cut short by `byte`, which is then replayed between keys, in the
    /// base table set while the key was being decoded.
    fn abort(&mut self, byte: u8, out: &mut Output<'_>) {
        if let Some(mut typed) = self.end_key() {
            typed.pop();
            self.give_back(typed, &mut out.forward);
        }
        self.take_next_base_after_key();
        self.replay.push_front(byte);
    }

    /// Gives the pane `typed`, the bytes of a key that fired nothing, by
    /// adding them to `forward`, when the base table is the root table.
    /// Under any other base they are dropped: in copy mode, typing never
    /// reaches the pane.
    fn give_back(&self, typed: Vec<u8>, forward: &mut Vec<u8>) {
        if self.base == TableId::ROOT {
            forward.extend(typed);
        } else if !typed.is_empty() {
            tracing::debug!(table = ?self.base, "dropped a key the base table does not bind");
        }
    }

    /// Ends the key being decoded, returning the bytes typed of it if they
    /// were kept.
    fn end_key(&mut self) -> Option<Vec<u8>> {
        self.pending = None;
        self.typed.take()
    }

    /// The prefix was typed: the next key is looked up in the prefix table.
    fn press_prefix(&mut self, out: &mut Output<'_>) {
        self.begun = self.taker;
        self.table = TableId::PREFIX;
        self.state = State::AwaitKey;
        out.activity = Activity {
            prefix_pressed: true,
            used: true,
        };
    }

    /// A byte between keys. It is forwarded as it is when the base table is
    /// the root table and not every byte is decoded; otherwise it starts a
    /// key of the base table.
    fn normal(&mut self, byte: u8, out: &mut Output<'_>) {
        if self.presses_prefix(byte, out) {
            self.press_prefix(out);
        } else if self.base == TableId::ROOT && !out.decodes_all {
            out.forward.push(byte);
        } else {
            self.table = self.base;
            self.typed = Some(vec![byte]);
            self.begun = self.taker;
            self.prefix(byte, out);
        }
    }

    /// A byte typed where a key of `self.table` is due. The prefix always
    /// wins in a key table other than the prefix table, as in tmux, unless
    /// what takes the keys takes it too. The key begun here belongs to what
    /// takes the keys now, whatever took them when the prefix was pressed.
    fn after_prefix(&mut self, byte: u8, out: &mut Output<'_>) {
        if self.table != TableId::PREFIX && self.presses_prefix(byte, out) {
            self.press_prefix(out);
            return;
        }
        self.begun = self.taker;
        if byte == ESC {
            self.pending = Some(Pending::Key(self.table));
        }
        self.prefix(byte, out);
    }

    fn prefix(&mut self, byte: u8, out: &mut Output<'_>) {
        match byte {
            ESC => self.state = Self::held_escape(false, out),
            _ => self.character(byte, false, out),
        }
    }

    /// An escape that arrived with `out`, held for `escape-time`, and at
    /// least long enough that the rest of a key in the next read is not cut
    /// off from it.
    fn held_escape(meta: bool, out: &Output<'_>) -> State {
        State::Esc {
            meta,
            due: out.now + out.keys.escape_time().max(MIN_PARTIAL_HOLD),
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
        } else if byte.is_ascii() || self.table != self.base {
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
            _ if self.is_prefix(byte, out) => self.abort(byte, out),
            _ if meta => self.skip_character(byte, out),
            _ => self.character(byte, true, out),
        }
    }

    fn skip_character(&mut self, byte: u8, out: &mut Output<'_>) {
        if let Some(need) = utf8_need(byte) {
            self.state = State::Skip { need };
        } else {
            if self.erase == Some(byte) {
                self.type_erase();
            }
            self.dropped(out);
        }
    }

    fn csi(&mut self, mut params: Vec<u8>, meta: bool, byte: u8, out: &mut Output<'_>) {
        if byte < 0x20 {
            self.abort(byte, out);
            return;
        }
        if (0x40..=0x7E).contains(&byte) {
            let reads_mouse = out.keys.mouse() || self.expects.mouse;
            if reads_mouse && params.first() == Some(&b'<') && matches!(byte, b'M' | b'm') {
                self.mouse_report(&params, byte, meta, out);
                return;
            }
            let reads_focus = out.keys.focus_events() || self.expects.focus;
            if reads_focus && params.is_empty() && matches!(byte, b'I' | b'O') {
                let pending = self.end_report(meta, out);
                self.resume(pending);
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

    /// A finished SGR mouse report. It leaves the prefix or repeat mode it
    /// cut into pending, so moving the mouse, dragging or letting go of a
    /// button cannot cancel a key binding. A button press or wheel turn is an
    /// act of its own and ends it, as in tmux. One that tmux binds to nothing
    /// is swallowed when it comes as the key typed after the prefix or as the
    /// first one in a table, as an unbound key is, and is still a use of the
    /// client; one that ends a repeat window is an event like any other.
    /// While the mouse option is off no report ends either mode: tmux hands
    /// an event to a program before it looks at its key tables then.
    /// A report that follows a held Escape (`meta`) leaves that Escape as a
    /// key of its own, which then uses up the prefix or repeat mode.
    fn mouse_report(&mut self, params: &[u8], final_byte: u8, meta: bool, out: &mut Output<'_>) {
        let pending = self.end_report(meta, out);
        let Some(event) = decode_sgr(params, final_byte) else {
            self.resume(pending);
            return;
        };
        if !out.keys.mouse() {
            self.resume(pending);
            out.mouse(event);
            return;
        }
        if event.kind.is_unbound_press() && matches!(pending, Some(Pending::Key(_))) {
            out.activity.used = true;
            return;
        }
        if !event.kind.is_press() {
            self.resume(pending);
        }
        out.mouse(event);
    }

    /// Ends the escape sequence of a report and returns the prefix or repeat
    /// mode it cut into. A held Escape (`meta`) is a key of its own: it is
    /// emitted first, with any typed before it, uses up that prefix or repeat
    /// mode, and nothing is returned. The report's own bytes, which begin at
    /// the last Escape, are not typed.
    fn end_report(&mut self, meta: bool, out: &mut Output<'_>) -> Option<Pending> {
        let pending = self.pending;
        self.reported = !meta;
        if meta {
            if let Some(typed) = &mut self.typed {
                let report = typed.iter().rposition(|&byte| byte == ESC);
                typed.truncate(report.unwrap_or(0));
            }
            self.emit(with_meta(KeyCode::Escape, Mods::default(), false), out);
            self.end_key();
            return None;
        }
        self.end_key();
        pending
    }

    /// Puts back the prefix or repeat mode that `end_report` returned, with
    /// the repeat window's deadline unchanged.
    fn resume(&mut self, pending: Option<Pending>) {
        match pending {
            Some(Pending::Key(table)) => {
                self.table = table;
                self.state = State::AwaitKey;
            }
            Some(Pending::Repeat { until, table }) => self.state = State::Repeat { until, table },
            Some(Pending::Swallowed) | None => {}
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
