//! Splits a client's raw input into bytes for the pane, keys typed after the
//! prefix or bound at the root, mouse events and focus reports, and pastes,
//! which reach the pane whole. In keys-only mode, which is on while a
//! `choose-tree` tree is on screen, a key typed without the prefix is a key
//! even when the root table does not bind it.

use std::time::{Duration, Instant};

use super::mouse::decode_sgr;
use super::paste::{Bracket, PASTE_END, PASTE_IDLE, PASTE_START};
use super::{InputAction, Key, KeyCode, Mods};
use crate::bindings::{KeyTable, TableId};

mod output;
mod sequence;

use output::Output;
pub(super) use sequence::{ESC, FINAL_KEYS, TILDE_KEYS};
use sequence::{char_key, csi_key, lookup, utf8_need, with_meta};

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
    /// A repeatable key was typed in `table`; keys typed until `until` are
    /// looked up in it again.
    Repeat { until: Instant, table: TableId },
    /// Inside a bracketed paste: every byte goes to the pane; `end` is how
    /// much of the end bracket has been seen.
    Paste { end: Bracket },
}

/// What the key being decoded cut into: a key table or repeat mode, which a
/// report other than a press leaves pending, or input that was swallowed.
#[derive(Debug, Clone, Copy)]
enum Pending {
    /// The next key is looked up in this table.
    Key(TableId),
    /// A repeatable key was typed in `table`; keys typed until `until` are
    /// looked up in it again.
    Repeat { until: Instant, table: TableId },
    /// The key began in input that was swallowed, so it ends without an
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
    /// The base table to take once the key being decoded, begun in the
    /// base table, has ended.
    next_base: Option<TableId>,
    /// When a root or repeat key that stopped part way is given up on and
    /// forwarded, or a paste that went quiet is over.
    partial_due: Option<Instant>,
    /// How much of a paste's start bracket the latest input bytes spell,
    /// whether they were decoded, forwarded or flushed.
    paste_start: Bracket,
    /// Whether the part of a start bracket seen so far was held as a key
    /// typed after the prefix that a reset then forgot, or as a key swallowed
    /// after a box that takes a line of text ended, so the pane has not had
    /// it yet. It lasts while the bytes after it carry the bracket on.
    start_held: bool,
    /// Whether the bytes held with `start_held` are those after the bracket's
    /// `ESC`, which ended as a key of its own, after the bytes of it that
    /// reached the pane before the base table stopped being the root table,
    /// or after bytes of it already read as keys, so they are the pane's, or
    /// keys of the base table, if the bracket does not complete.
    start_owed: bool,
    /// Where the pane's share of the start bracket in progress ends, once a
    /// byte of it has been withheld from the pane: the pane had the bytes
    /// before it, and is given the bracket from there on if it completes.
    /// `None` while no byte of the bracket was withheld. It is fixed by the
    /// first byte withheld (see [`PrefixDecoder::withhold_start`]) and kept
    /// until the bracket completes or breaks off, whatever the bytes after
    /// it are read as, so the pane is never given a byte twice or not at
    /// all.
    start_sent: Option<usize>,
    /// How many of the start bracket's bytes were read as keys, which a
    /// bracket that breaks off does not read again. Kept as long as
    /// `start_sent`.
    start_keyed: usize,
    /// The bytes of a key typed in repeat mode or without the prefix, kept so
    /// that a key that is not a binding can still reach the pane as it was
    /// typed.
    typed: Option<Vec<u8>>,
    /// What the key being decoded cut into.
    pending: Option<Pending>,
    /// What the client did that its callers ask about.
    activity: Activity,
    /// Whether the next key typed is taken by something that runs no
    /// binding, as the pane numbers take it: a key typed after the prefix
    /// then opens no repeat window, so the keys after it need the prefix.
    next_key_taken: bool,
    /// How keys typed without the prefix are given; see
    /// [`PrefixDecoder::set_keys_only`].
    root_keys: RootKeys,
}

/// What a client did since its decoder's callers last asked, which they
/// take one flag at a time.
#[derive(Debug, Default)]
struct Activity {
    /// Whether the prefix was pressed since
    /// [`PrefixDecoder::take_prefix_press`] was last called. A bare prefix
    /// yields no action, yet it is a key typed.
    prefix_pressed: bool,
    /// Whether the client used its input since [`PrefixDecoder::take_use`]
    /// was last called.
    used: bool,
}

/// How a decoder gives the keys typed without the prefix.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum RootKeys {
    /// As keys when bound at the root, else as bytes for the pane.
    #[default]
    AsBound,
    /// Always as keys, bound or not: something on the client's screen takes
    /// them.
    AsKeys,
}

impl Default for PrefixDecoder {
    /// A decoder between keys, whose base table is the root table.
    fn default() -> PrefixDecoder {
        PrefixDecoder {
            state: State::default(),
            table: TableId::default(),
            base: TableId::ROOT,
            next_base: None,
            partial_due: None,
            paste_start: Bracket::default(),
            start_held: false,
            start_owed: false,
            start_sent: None,
            start_keyed: 0,
            typed: None,
            pending: None,
            activity: Activity::default(),
            next_key_taken: false,
            root_keys: RootKeys::default(),
        }
    }
}

impl PrefixDecoder {
    /// Decodes `bytes`, which arrived at `now`, under `keys`' prefixes,
    /// coalescing adjacent forwarded bytes into one action. A repeat that ran
    /// out before `now` is over, and so are a held Escape that was due and a
    /// paste that went quiet for [`PASTE_IDLE`], so the result does not depend
    /// on whether a deadline was handled first. No key is acted on in
    /// between, so a key that changes what takes the keys after it is not
    /// honoured by the rest.
    #[cfg(test)]
    pub(crate) fn feed(&mut self, bytes: &[u8], now: Instant, keys: &KeyTable) -> Vec<InputAction> {
        let (mut actions, mut used) = self.feed_until_switch(bytes, now, keys);
        while let Some(rest) = bytes.get(used..).filter(|rest| !rest.is_empty()) {
            let (more, count) = self.feed_until_switch(rest, now, keys);
            actions.extend(more);
            used += count;
        }
        actions
    }

    /// Decodes `bytes` as [`PrefixDecoder::feed`] does, but only up to and
    /// including the first key whose binding can change what takes the keys
    /// after it (see [`KeyTable::changes_table`]), returning the actions so
    /// far and how many of `bytes` they came from. The caller acts on them,
    /// which may switch the table with [`PrefixDecoder::switch_table`] or
    /// open a tree that takes every key, then decodes the rest. A key that
    /// was due when `now` came and can change what takes the keys
    /// stops the pass before any of `bytes`, so the count is 0; the next call
    /// cannot stop that way again.
    pub(crate) fn feed_until_switch(
        &mut self,
        bytes: &[u8],
        now: Instant,
        keys: &KeyTable,
    ) -> (Vec<InputAction>, usize) {
        self.feed_until_switch_decoding(bytes, now, keys, false)
    }

    /// Decodes `bytes` as [`PrefixDecoder::feed_until_switch`] does,
    /// decoding every byte into keys when `every_byte`, whatever `keys` say,
    /// as while a box that takes a line of text is up: the box is then given
    /// only whole keys and whole characters, and never part of a paste,
    /// however the input is split across reads.
    pub(crate) fn feed_until_switch_decoding(
        &mut self,
        bytes: &[u8],
        now: Instant,
        keys: &KeyTable,
        every_byte: bool,
    ) -> (Vec<InputAction>, usize) {
        self.take_next_base();
        let (mut actions, expired_switch) = self.expire_checked(now, keys);
        if actions.iter().any(InputAction::is_typed) {
            self.next_key_taken = false;
        }
        if expired_switch {
            return (actions, 0);
        }
        let mut out = Output::new(keys, now, self.root_keys == RootKeys::AsKeys);
        out.decodes_all |= every_byte;
        let mut used = 0;
        for &byte in bytes {
            self.step(byte, &mut out);
            self.take_next_base();
            used += 1;
            if out.stopped() {
                break;
            }
        }
        if used > 0 {
            self.settle(&mut out);
        }
        actions.extend(out.finish());
        self.note_use(&actions);
        (actions, used)
    }

    /// While on, every byte is decoded into keys, and a key typed without the
    /// prefix is given as a key of the root table, bound or not, instead of
    /// reaching the pane. A `choose-tree` tree turns it on while it is shown.
    pub(crate) fn set_keys_only(&mut self, on: bool) {
        self.root_keys = if on {
            RootKeys::AsKeys
        } else {
            RootKeys::AsBound
        };
    }

    /// Whether `bytes`, about to be decoded, hold or continue a bracketed
    /// paste: the decoder is inside one, or `bytes` hold a start bracket.
    pub(crate) fn holds_paste(&self, bytes: &[u8]) -> bool {
        matches!(self.state, State::Paste { .. })
            || bytes
                .windows(PASTE_START.len())
                .any(|window| window == PASTE_START)
    }

    /// Notes whether `actions`, decoded from input, hold a use of the
    /// client.
    fn note_use(&mut self, actions: &[InputAction]) {
        self.activity.used |= actions.iter().any(InputAction::is_use);
    }

    /// What to do with a key left part way at the end of a read. A root key,
    /// or a key typed in the repeat window, whose bytes reach the pane unless
    /// it is a binding, is given `escape-time`, as in tmux: forwarding the
    /// start of an escape sequence at once would let the rest of it, in the
    /// next read, be decoded as keys of its own and fire a binding. A key
    /// typed straight after the prefix waits as long as it takes: it never
    /// reaches the pane. A paste is given [`PASTE_IDLE`] from its latest read,
    /// and the rest of a start bracket held after its `ESC` ended as a key
    /// is given `escape-time` too.
    fn settle(&mut self, out: &mut Output<'_>) {
        self.partial_due = None;
        if let State::Paste { .. } = self.state {
            self.partial_due = Some(out.now + PASTE_IDLE);
            return;
        }
        if self.start_owed {
            self.partial_due = Some(out.now + out.keys.escape_time().max(MIN_PARTIAL_HOLD));
            return;
        }
        if self.table != self.base && self.typed.is_none() {
            return;
        }
        match self.state {
            State::Csi { .. } | State::Ss3 { .. } | State::Utf8 { .. } | State::Skip { .. } => {
                self.partial_due = Some(out.now + out.keys.escape_time().max(MIN_PARTIAL_HOLD));
            }
            _ => {}
        }
    }

    /// Makes `base` the table keys typed without the prefix are looked up
    /// in from the next key on. A key in progress keeps the table it began
    /// in.
    pub(crate) fn set_base(&mut self, base: TableId) {
        let in_base_key = self.typed.is_some() && self.table == self.base;
        if in_base_key && base != self.base {
            self.next_base = Some(base);
        } else {
            self.base = base;
            self.next_base = None;
        }
    }

    /// Takes the base table [`PrefixDecoder::set_base`] put off, once no
    /// key is being decoded.
    fn take_next_base(&mut self) {
        if self.typed.is_none()
            && let Some(base) = self.next_base.take()
        {
            self.base = base;
        }
    }

    /// Whether the prefix was pressed since the last call. Pressing it yields
    /// no action until the key after it, so this is how a caller learns that
    /// the client typed.
    pub(crate) fn take_prefix_press(&mut self) -> bool {
        std::mem::take(&mut self.activity.prefix_pressed)
    }

    /// Whether the client used its input since the last call: it pressed the
    /// prefix, or its input decoded to an action that
    /// [`InputAction::is_use`] accepts. Bytes held undecided are no use
    /// until they decode to one, in a later read or when their deadline
    /// passes, so a focus report or pointer motion split across reads is
    /// never taken for one.
    pub(crate) fn take_use(&mut self) -> bool {
        std::mem::take(&mut self.activity.used)
    }

    /// Says whether the next key typed is taken by something that runs no
    /// binding, the pane numbers: if it is a key typed after the prefix, it
    /// opens no repeat window. Callers say so before each read and each
    /// deadline, since what is on the client's screen changes between them.
    pub(crate) fn set_next_key_taken(&mut self, taken: bool) {
        self.next_key_taken = taken;
    }

    /// Whether the prefix was the last key typed and nothing of the key
    /// after it has arrived.
    pub(crate) fn awaits_key_after_prefix(&self) -> bool {
        matches!(self.state, State::AwaitKey) && self.table == TableId::PREFIX
    }

    /// How many input bytes the decoder holds: those typed of a key in
    /// progress, a control sequence's parameters and a character's bytes so
    /// far. The `keys` fuzz target checks it stays within [`MAX_PENDING`].
    pub(crate) fn pending_len(&self) -> usize {
        let held = match &self.state {
            State::Csi { params, .. } => params.len(),
            State::Utf8 { buf, .. } => buf.len(),
            _ => 0,
        };
        self.typed.as_ref().map_or(0, Vec::len) + held
    }

    /// When a held Escape becomes a key of its own, a key that stopped part
    /// way (a root key, or one typed in the repeat window) or the held rest
    /// of a start bracket is forwarded, or a paste that went quiet is over,
    /// if any of them is waiting.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        match self.state {
            State::Esc { due, .. } => Some(due),
            State::Csi { .. }
            | State::Ss3 { .. }
            | State::Utf8 { .. }
            | State::Skip { .. }
            | State::Paste { .. } => self.partial_due,
            State::Normal if self.start_owed => self.partial_due,
            _ => None,
        }
    }

    /// Ends a held Escape that nothing followed by `now`, returning the key
    /// it was, or the bytes it was typed as in repeat mode. A root or repeat
    /// key left part way that long is forwarded as typed, and so is the rest
    /// of a start bracket held after its `ESC` ended as a key. A paste that
    /// went quiet that long is over, and input after it is decoded again.
    pub(crate) fn expire(&mut self, now: Instant, keys: &KeyTable) -> Vec<InputAction> {
        self.expire_checked(now, keys).0
    }

    /// [`PrefixDecoder::expire`], and whether a key it ended can change what
    /// takes the keys after it.
    fn expire_checked(&mut self, now: Instant, keys: &KeyTable) -> (Vec<InputAction>, bool) {
        if self.deadline().is_none_or(|due| now < due) {
            return (Vec::new(), false);
        }
        let mut out = Output::new(keys, now, self.root_keys == RootKeys::AsKeys);
        self.partial_due = None;
        match std::mem::take(&mut self.state) {
            State::Esc { meta, .. } => {
                self.emit(with_meta(KeyCode::Escape, Mods::default(), meta), &mut out);
                // An Escape that was a key and not forwarded may still be a
                // start bracket's first byte: the pane must get the bracket
                // whole, so the rest is held until it completes or fails.
                self.start_owed = self.paste_start.started() && out.forward.is_empty();
                if self.start_owed {
                    self.start_keyed = 1;
                    self.withhold_start(0);
                }
            }
            State::Paste { .. } => {
                tracing::debug!(
                    idle = ?PASTE_IDLE,
                    "a paste had no end bracket in time; decoding keys again"
                );
            }
            State::Normal if self.start_owed => {
                self.release_owed(self.paste_start.seen(), &mut out);
            }
            _ => self.dropped(&mut out),
        }
        self.take_next_base();
        let switches = out.stopped();
        let actions = out.finish();
        self.note_use(&actions);
        (actions, switches)
    }

    /// Forgets a half-typed key and any repeat in progress, returning the
    /// bytes typed of a key that never finished: they are the pane's input.
    /// A paste in progress, and a start bracket partly seen, survive it: the
    /// rest of the paste is still the pane's input. A start bracket held as a
    /// key after the prefix stays held until it completes, when the pane is
    /// given all of it, or turns out to be a key, which is forgotten. One
    /// held after its `ESC` ended as a key stays owed to the pane.
    pub(crate) fn reset(&mut self) -> Vec<InputAction> {
        let base = self.base;
        let typed = self.typed.take().filter(|typed| !typed.is_empty());
        let start_held = self.start_held
            || (typed.is_none()
                && self.paste_start.started()
                && matches!(self.state, State::Esc { .. } | State::Csi { .. }));
        let kept = match std::mem::take(&mut self.state) {
            paste @ State::Paste { .. } => PrefixDecoder {
                state: paste,
                partial_due: self.partial_due,
                ..PrefixDecoder::default()
            },
            _ => PrefixDecoder::default(),
        };
        *self = PrefixDecoder {
            base,
            root_keys: self.root_keys,
            next_base: self.next_base,
            paste_start: self.paste_start,
            start_held,
            start_owed: self.start_owed && start_held,
            start_sent: self.start_sent,
            start_keyed: self.start_keyed,
            ..kept
        };
        if start_held {
            self.withhold_start(0);
        }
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

    /// Makes the next key typed be looked up in `table`, as after the prefix
    /// for the prefix table, until it is typed or, for a table whose key
    /// repeats, `repeat-time` after the last of them. The base table (see
    /// [`PrefixDecoder::set_base`]) is where keys are looked up between
    /// keys, and switching to the root table returns to it. A paste in
    /// progress is left alone.
    /// The key that asked for the switch has ended by now, so no half-typed
    /// key is lost with the repeat window dropped.
    pub(crate) fn switch_table(&mut self, table: TableId) {
        if matches!(self.state, State::Paste { .. }) {
            return;
        }
        drop(self.reset());
        if table != TableId::ROOT {
            self.table = table;
            self.state = State::AwaitKey;
        }
    }

    /// Swallows the input decoded so far, which ended a box that takes a
    /// line of text at `now`, under `keys`: a key table or repeat mode in it
    /// is forgotten, and a key it left part way has its rest swallowed too,
    /// when it arrives or when the key is given up on, after `escape-time`,
    /// also for a key typed after the prefix. Its rest may still begin a
    /// paste, which reaches the pane whole, even once the key is given up
    /// on. A paste in progress, and the rest of a start bracket held after
    /// its `ESC` ended as a key, are left as they are.
    pub(crate) fn discard(&mut self, now: Instant, keys: &KeyTable) {
        let due = now + keys.escape_time().max(MIN_PARTIAL_HOLD);
        self.typed = None;
        match std::mem::take(&mut self.state) {
            State::Normal | State::AwaitKey | State::Repeat { .. } => {
                self.table = TableId::ROOT;
                self.pending = None;
                return;
            }
            paste @ State::Paste { .. } => {
                self.state = paste;
                self.pending = None;
                return;
            }
            key => self.state = key,
        }
        self.table = TableId::ROOT;
        self.pending = Some(Pending::Swallowed);
        self.partial_due = Some(due);
        if self.paste_start.started() && matches!(self.state, State::Esc { .. } | State::Csi { .. })
        {
            self.withhold_start(0);
        }
    }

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
    /// whose earlier bytes were already forwarded, flushed or held through a
    /// reset, so it is not decoded whatever the decoding mode, but forwarded
    /// or held as [`PrefixDecoder::carry_start`] says. A bracket held
    /// after its `ESC` ended as a key and then broken off gives the pane the
    /// bytes held, before `byte` is decoded.
    fn watch_paste_start(&mut self, state: &State, byte: u8, out: &mut Output<'_>) -> bool {
        let seen = self.paste_start.seen();
        let continues = self.paste_start.extends(PASTE_START, byte);
        if self.paste_start.advance(PASTE_START, byte) {
            self.begin_paste(state, seen, byte, out);
            true
        } else if continues && matches!(state, State::Normal) {
            if !self.start_held {
                self.carry_start(seen, byte, out);
            }
            true
        } else {
            if self.start_owed {
                self.release_owed(seen, out);
            } else {
                self.start_held &= continues;
            }
            if !continues {
                self.start_sent = None;
                self.start_keyed = 0;
            }
            false
        }
    }

    /// Carries on a start bracket, `seen` bytes of which were seen, with
    /// `byte`: the pane is given it under the root table while it has had
    /// every byte of the bracket, so that it has the bracket whole if it
    /// completes. Otherwise, under any other base, which the base became
    /// after those bytes, or once a byte of the bracket was withheld, it is
    /// withheld with the rest, and given back if the bracket does not
    /// complete.
    fn carry_start(&mut self, seen: usize, byte: u8, out: &mut Output<'_>) {
        if self.base == TableId::ROOT && self.start_sent.is_none() {
            out.forward.push(byte);
        } else {
            self.start_owed = true;
            self.withhold_start(seen);
        }
    }

    /// Withholds from the pane the bytes of the start bracket in progress
    /// from here on, the pane having had the first `sent` of them unless an
    /// earlier byte of the bracket was already withheld, which fixed where
    /// the pane's share ends.
    fn withhold_start(&mut self, sent: usize) {
        self.start_held = true;
        self.start_sent.get_or_insert(sent);
    }

    /// Gives back the withheld bytes of a start bracket, `seen` bytes into
    /// it, that were not yet read as keys and did not complete it: to the
    /// pane under the root table, and as keys of any other base table, which
    /// never types into the pane. The pane's share of the bracket stays
    /// where it was, so that if the bracket still completes, the pane is
    /// given what it has not had.
    fn release_owed(&mut self, seen: usize, out: &mut Output<'_>) {
        self.start_owed = false;
        self.start_held = false;
        let sent = self.start_sent.unwrap_or_default();
        let owed = PASTE_START
            .get(sent.max(self.start_keyed)..seen)
            .unwrap_or_default();
        if self.base == TableId::ROOT {
            out.forward.extend_from_slice(owed);
            self.start_sent = None;
        } else {
            self.start_keyed = self.start_keyed.max(seen);
            for &byte in owed {
                self.normal(byte, out);
            }
        }
    }

    fn repeat(&mut self, until: Instant, table: TableId, byte: u8, out: &mut Output<'_>) {
        if out.now > until {
            self.normal(byte, out);
        } else if out.keys.is_prefix(byte) {
            self.press_prefix();
        } else {
            if byte == ESC {
                self.pending = Some(Pending::Repeat { until, table });
            }
            self.table = table;
            self.typed = Some(vec![byte]);
            self.prefix(byte, out);
        }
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
    /// as keys, unless a reset left them held. Those forwarded in this read
    /// end the bytes forwarded so far, and are taken back to be pasted.
    fn start_bracket(
        &mut self,
        interrupted: &State,
        seen: usize,
        byte: u8,
        out: &mut Output<'_>,
    ) -> Vec<u8> {
        self.start_owed = false;
        let typed = self.typed.take();
        let sent = self.start_sent.take().unwrap_or_default();
        self.start_keyed = 0;
        if std::mem::take(&mut self.start_held) {
            return PASTE_START.get(sent..).unwrap_or_default().to_vec();
        }
        let mut bracket = match (interrupted, typed) {
            (State::Csi { .. }, None) => return PASTE_START.to_vec(),
            (State::Csi { .. }, Some(mut typed)) => {
                let bracket = typed.split_off(typed.len().saturating_sub(seen));
                out.forward.extend(typed);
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
    /// one that fires. After the prefix, only repeat mode keeps the bytes, and
    /// there a key that does not repeat falls through to the base table, as
    /// in tmux. A key of the base table that is not bound is typed text,
    /// whatever it decoded to, when the base is the root table, and is
    /// dropped under any other base.
    fn emit(&mut self, key: Key, out: &mut Output<'_>) {
        if matches!(self.pending, Some(Pending::Swallowed)) {
            self.end_key();
            return;
        }
        let table = self.table;
        let base = self.base;
        let typed = self.end_key();
        if table == base {
            match typed {
                Some(typed) if !out.keys_only && out.keys.get(base, &key).is_none() => {
                    self.give_back(typed, &mut out.forward);
                }
                _ => out.key(key, table),
            }
            return;
        }
        let taken = self.next_key_taken && !out.typed();
        let repeats = out.keys.repeats(table, &key);
        match typed {
            Some(_) if !repeats && (out.keys_only || out.keys.get(base, &key).is_some()) => {
                out.key(key, base);
            }
            Some(typed) if !repeats => self.give_back(typed, &mut out.forward),
            _ => out.key(key, table),
        }
        if repeats && !taken {
            self.state = State::Repeat {
                until: out.now + out.keys.repeat_time(),
                table,
            };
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

    /// A key cut short by `byte`, which is then read as ordinary input, in
    /// the base table set while the key was being decoded.
    fn abort(&mut self, byte: u8, out: &mut Output<'_>) {
        if let Some(mut typed) = self.end_key() {
            typed.pop();
            self.give_back(typed, &mut out.forward);
        }
        self.take_next_base();
        self.normal(byte, out);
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
    fn press_prefix(&mut self) {
        self.table = TableId::PREFIX;
        self.state = State::AwaitKey;
        self.activity.prefix_pressed = true;
        self.activity.used = true;
    }

    /// A byte between keys. It is forwarded as it is when the base table is
    /// the root table and not every byte is decoded; otherwise it starts a
    /// key of the base table.
    fn normal(&mut self, byte: u8, out: &mut Output<'_>) {
        if out.keys.is_prefix(byte) {
            self.press_prefix();
        } else if self.base == TableId::ROOT && !out.decodes_all {
            out.forward.push(byte);
        } else {
            self.table = self.base;
            self.typed = Some(vec![byte]);
            self.prefix(byte, out);
        }
    }

    /// A byte typed where a key of `self.table` is due. The prefix always
    /// wins in a key table other than the prefix table, as in tmux.
    fn after_prefix(&mut self, byte: u8, out: &mut Output<'_>) {
        if self.table != TableId::PREFIX && out.keys.is_prefix(byte) {
            self.press_prefix();
            return;
        }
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
                self.mouse_report(&params, byte, meta, out);
                return;
            }
            if out.keys.focus_events() && params.is_empty() && matches!(byte, b'I' | b'O') {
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
    /// act of its own and ends it, as in tmux. A report that follows a held
    /// Escape (`meta`) leaves that Escape as a key of its own, which then uses
    /// up the prefix or repeat mode.
    fn mouse_report(&mut self, params: &[u8], final_byte: u8, meta: bool, out: &mut Output<'_>) {
        let pending = self.end_report(meta, out);
        let Some(event) = decode_sgr(params, final_byte) else {
            self.resume(pending);
            return;
        };
        if !event.kind.is_press() {
            self.resume(pending);
        }
        out.mouse(event);
    }

    /// Ends the escape sequence of a report and returns the prefix or repeat
    /// mode it cut into. A held Escape (`meta`) is a key of its own: it is
    /// emitted first, uses up that prefix or repeat mode, and nothing is
    /// returned.
    fn end_report(&mut self, meta: bool, out: &mut Output<'_>) -> Option<Pending> {
        let pending = self.pending;
        if meta {
            if let Some(typed) = &mut self.typed {
                typed.truncate(1);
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
