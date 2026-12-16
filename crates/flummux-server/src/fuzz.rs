//! Test support for the `keys` fuzz target in `fuzz/`; not part of this
//! crate's supported API.
//!
//! The target decodes a client's input, which is untrusted, through the
//! prefix decoder under a key table the input picks: mouse decoding,
//! focus events, root bindings, a second prefix and a named key table the
//! input can enter and leave, each on or off; and with the keys taken by
//! a pane, a dead pane that a key closes, the pane numbers or one of the
//! kinds of floating box, some of which go after one key. It feeds the
//! input in chunks, moves the clock, lets deadlines pass and resets the
//! decoder, as the input says, and checks that:
//!
//! - the bytes the decoder holds stay within a fixed bound after every step,
//!   however long the input;
//! - the bytes it gives the pane, in order across every feed, expiry and
//!   reset, are a subsequence of the input, and so are the bytes typed that
//!   it gives what covers the pane: none is invented or doubled. The two are
//!   apart because a paste whose first bytes went to a box as a key given up
//!   on still reaches the pane whole;
//! - once a final expiry an hour after the last step has run, the pane has
//!   been given exactly the input when no input byte is a prefix byte, and
//!   either the table decodes nothing and a live pane takes the keys, or the
//!   mouse is off, no key, mouse event or focus report was decoded and
//!   nothing covering the pane was given bytes.
//!
//! Outside those conditions the decoder consumes bytes on purpose, so the
//! last check does not apply: anything after the prefix, bound or not (as in
//! tmux), a bound root key, any key typed while something that covers the
//! pane takes it, a key in a named table, a focus report, and an SGR mouse report while the mouse is
//! on, malformed ones included.

use std::time::{Duration, Instant};

use flummux_protocol::fuzz::FuzzInput;

use crate::bindings::{Binding, KeyTable};
use crate::keys::{BoxKind, InputAction, MAX_PENDING, PrefixDecoder, Taker};

/// The op that resets the decoder.
const RESET: u8 = 0xFF;
/// The op that moves the clock [`JUMP_BY`] and lets deadlines pass.
const JUMP: u8 = 0xFE;
/// How far the clock moves on [`JUMP`].
const JUMP_BY: Duration = Duration::from_secs(10);
/// How long after the last op the final expiry runs.
const FINAL_EXPIRY: Duration = Duration::from_secs(60 * 60);

/// The flag that turns mouse decoding on.
const MOUSE: u8 = 1;
/// The flag that turns focus events on.
const FOCUS: u8 = 2;
/// The flag that adds [`ROOT_BINDINGS`].
const ROOT: u8 = 4;
/// The flag that makes `C-a` the second prefix.
const PREFIX2: u8 = 8;
/// The flag that adds [`TABLES_ROOT_KEY`] and [`TABLES_BINDINGS`].
const TABLES: u8 = 16;
/// How far right the bits of the flags that choose the [`Taker`] are shifted
/// to be read as a number.
const TAKER_SHIFT: u32 = 5;

/// The `[root-bindings]` entries the [`ROOT`] flag adds.
const ROOT_KEYS: &str = "\"M-x\" = \"next-window\"\nF5 = \"last-window\"\n";
/// The `[root-bindings]` entry the [`TABLES`] flag adds: a way into the key
/// table `t` without the prefix.
const TABLES_ROOT_KEY: &str = "F6 = \"switch-client -T t\"\n";
/// What the [`TABLES`] flag adds besides [`TABLES_ROOT_KEY`]: `T` after the
/// prefix enters the key table `t`, which repeats `h`, binds `Escape` and
/// `M-x` (which stays in `t`) and leaves for the root table with `x`.
const TABLES_BINDINGS: &str = "[bindings]\nT = \"switch-client -T t\"\n[key-tables.t]\nh = { command = \"next-window\", repeat = true }\nEscape = \"last-window\"\n\"M-x\" = \"switch-client -T t\"\nx = \"switch-client -T root\"\n";

/// Test support: the body of the `keys` fuzz target, also run over the seed
/// corpus by this module's seed test; the crate itself does not call it.
///
/// Reads `data` as `flags op*`. The bits of `flags` turn on mouse decoding
/// (1), focus events (2), `[root-bindings]` for `M-x` and `F5` (4),
/// `prefix2 = "C-a"` (8) and a key table `t` entered with the prefix and `T`
/// or with `F6`, in which keys repeat, switch to `t` again or switch to the
/// root table (16). The top three bits, read as a number, choose what takes
/// the keys: the pane (0), a tree (1), a dead pane that a key closes (2), the
/// pane numbers (3), a box that any key closes (4), a box that asks (5), or a
/// box that any key closes (6) or the pane numbers (7) until the first thing
/// typed, then the pane. Every other option is the default (prefix `C-b`). A key
/// bound to `switch-client` switches the decoder's table as the server does,
/// and the rest of its read is decoded after that.
/// The ops are:
///
/// - `0xFF` resets the decoder;
/// - `0xFE` moves the clock 10 s on and lets every deadline due pass;
/// - `ms len data` moves the clock `ms` milliseconds on, lets a deadline
///   pass if it is due, as the server's timer would, then feeds the `len`
///   bytes of `data`.
///
/// A byte past the end of `data` reads as 0. The clock is one base instant
/// plus offsets, so the run depends only on `data`. If the table for `flags`
/// cannot be built, the body returns at once; this module's tests check that
/// every combination of flags builds one.
///
/// # Panics
///
/// Panics when a check fails; that is the finding:
///
/// - K1, bounded: after an op, the decoder holds more than 72 bytes, a
///   bound that does not grow with the input;
/// - K2, nothing invented or doubled: the bytes given to the pane, or those
///   given to what covers it, are not a subsequence of the input;
/// - K3, nothing lost: the bytes given to the pane differ from the input
///   although no input byte is a prefix byte, and either the table decodes
///   nothing and a live pane takes the keys, or the mouse is off, no key,
///   mouse event or focus report was decoded and nothing covering the pane
///   was given bytes.
pub fn decode_keys(data: &[u8]) {
    let mut input = FuzzInput::new(data);
    let flags = input.byte();
    let Some(keys) = table(flags) else {
        return;
    };
    let mut run = Run::new(&keys, flags);
    while !input.is_empty() {
        match input.byte() {
            RESET => {
                let actions = run.decoder.reset();
                run.record(actions);
            }
            JUMP => {
                run.now += JUMP_BY;
                run.expire();
            }
            ms => {
                run.now += Duration::from_millis(u64::from(ms));
                if run.decoder.deadline().is_some_and(|due| due <= run.now) {
                    run.expire();
                }
                let len = usize::from(input.byte());
                run.feed(input.take(len));
            }
        }
        run.check_pending();
    }
    run.now += FINAL_EXPIRY;
    run.expire();
    run.check_pending();
    run.check_output();
}

/// One run of the decoder over a fuzz input, and what it has done so far.
struct Run<'a> {
    keys: &'a KeyTable,
    /// What takes the keys.
    taker: Taker,
    /// Whether the first thing typed takes it away, leaving the pane.
    taker_goes: bool,
    /// Whether what takes the keys has every byte decoded from the start.
    taker_decodes: bool,
    decoder: PrefixDecoder,
    now: Instant,
    /// Every byte fed, in order.
    fed: Vec<u8>,
    /// Every byte forwarded to the pane, in order.
    forwarded: Vec<u8>,
    /// Every byte typed that went to what covers the pane, in order.
    covered: Vec<u8>,
    /// Whether a key, mouse event or focus report was decoded.
    decoded: bool,
}

impl<'a> Run<'a> {
    fn new(keys: &'a KeyTable, flags: u8) -> Self {
        let (taker, taker_goes) = taker(flags);
        Run {
            keys,
            taker,
            taker_goes,
            taker_decodes: taker != Taker::Pane,
            decoder: PrefixDecoder::default(),
            now: Instant::now(),
            fed: Vec::new(),
            forwarded: Vec::new(),
            covered: Vec::new(),
            decoded: false,
        }
    }

    fn feed(&mut self, bytes: &[u8]) {
        self.fed.extend_from_slice(bytes);
        self.run_read(bytes);
    }

    fn expire(&mut self) {
        self.run_read(&[]);
    }

    /// Decodes `bytes` a step at a time, acting on each step before the next,
    /// as the server does.
    fn run_read(&mut self, bytes: &[u8]) {
        let mut rest = bytes;
        loop {
            self.decoder.set_taker(self.taker);
            let step = self.decoder.decode_next(rest, self.now, self.keys);
            self.decoder.take_prefix_press();
            self.act(step.actions);
            if step.done {
                break;
            }
            rest = rest.get(step.used..).unwrap_or_default();
        }
    }

    /// Records `actions` and has their keys run, then switches the decoder's
    /// table if one of them is a key bound to `switch-client`, as running it
    /// does. Something typed takes away a taker that goes.
    fn act(&mut self, actions: Vec<InputAction>) {
        for action in &actions {
            if let InputAction::Key { key, table } = action {
                self.decoder.key_ran(key, *table, self.now, self.keys);
            }
        }
        let typed = actions.iter().any(InputAction::is_typed);
        let switch = actions.iter().find_map(|action| match action {
            InputAction::Key { key, table } => match &self.keys.get(*table, key)?.binding {
                Binding::SwitchClient(name) => self.keys.table_named(name),
                _ => None,
            },
            _ => None,
        });
        self.record(actions);
        if typed && self.taker_goes {
            self.taker = Taker::Pane;
        }
        if let Some(table) = switch {
            self.decoder.switch_table(table);
        }
    }

    fn record(&mut self, actions: Vec<InputAction>) {
        for action in actions {
            match action {
                InputAction::Forward(bytes) if self.taker.covers_pane() => {
                    self.covered.extend(bytes);
                }
                InputAction::Forward(bytes) | InputAction::Paste { bytes, .. } => {
                    self.forwarded.extend(bytes);
                }
                InputAction::Key { .. } | InputAction::Mouse(_) | InputAction::Focus(_) => {
                    self.decoded = true;
                }
            }
        }
    }

    /// K1.
    fn check_pending(&self) {
        let pending = self.decoder.pending_len();
        assert!(
            pending <= MAX_PENDING,
            "K1: the decoder holds {pending} bytes, over {MAX_PENDING}"
        );
    }

    /// K2 and K3.
    fn check_output(&self) {
        assert!(
            is_subsequence(&self.forwarded, &self.fed),
            "K2: forwarded {:02x?} is not a subsequence of the input {:02x?}",
            self.forwarded,
            self.fed
        );
        assert!(
            is_subsequence(&self.covered, &self.fed),
            "K2: {:02x?}, given to what covers the pane, is not a subsequence of the input {:02x?}",
            self.covered,
            self.fed
        );
        let no_prefix = !self.fed.iter().any(|&byte| self.keys.is_prefix(byte));
        let decodes_all = self.keys.decodes_all() || self.taker_decodes;
        let nothing_consumed =
            !decodes_all || (!self.keys.mouse() && !self.decoded && self.covered.is_empty());
        if no_prefix && nothing_consumed {
            assert_eq!(
                self.forwarded, self.fed,
                "K3: the pane was not given the input as typed"
            );
        }
    }
}

/// What takes the keys for `flags` (see [`decode_keys`]), and whether the
/// first thing typed takes it away.
fn taker(flags: u8) -> (Taker, bool) {
    let shown = |kind| Taker::Box { nth: 1, kind };
    match flags >> TAKER_SHIFT {
        0 => (Taker::Pane, false),
        1 => (shown(BoxKind::Tree), false),
        2 => (Taker::ClosingPane, false),
        3 => (Taker::Numbers, false),
        4 => (shown(BoxKind::Every), false),
        5 => (shown(BoxKind::Asks), false),
        6 => (shown(BoxKind::Every), true),
        _ => (Taker::Numbers, true),
    }
}

/// The key table for `flags` (see [`decode_keys`]), built from a config the
/// way the server builds it, or `None` if that config fails to parse or
/// resolve.
fn table(flags: u8) -> Option<KeyTable> {
    let mut text = format!(
        "[options]\nmouse = {}\nfocus-events = {}\n",
        flags & MOUSE != 0,
        flags & FOCUS != 0
    );
    if flags & PREFIX2 != 0 {
        text.push_str("prefix2 = \"C-a\"\n");
    }
    let mut root_keys = String::new();
    if flags & ROOT != 0 {
        root_keys.push_str(ROOT_KEYS);
    }
    if flags & TABLES != 0 {
        root_keys.push_str(TABLES_ROOT_KEY);
    }
    if !root_keys.is_empty() {
        text.push_str("[root-bindings]\n");
        text.push_str(&root_keys);
    }
    if flags & TABLES != 0 {
        text.push_str(TABLES_BINDINGS);
    }
    let config = flummux_config::parse(&text).ok()?;
    let specs = config.bindings().ok()?;
    let tables = config.key_tables().ok()?;
    let options = &config.options;
    let keys = KeyTable::from_specs(
        &options.prefix,
        &options.prefix2,
        options.repeat_time,
        options.escape_time,
        &tables,
        &specs,
    )
    .ok()?;
    Some(
        keys.with_mouse(options.mouse)
            .with_focus_events(options.focus_events),
    )
}

/// Whether every byte of `sub` appears in `of`, in order, each matched to a
/// byte of its own.
fn is_subsequence(sub: &[u8], of: &[u8]) -> bool {
    let mut rest = of.iter();
    sub.iter()
        .all(|byte| rest.any(|candidate| candidate == byte))
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use flummux_protocol::fuzz::check_seeds;

    use super::{JUMP, Run, TABLES, TAKER_SHIFT, decode_keys, is_subsequence, table};
    use crate::keys::{MAX_PENDING, PrefixDecoder};

    #[test]
    fn the_seed_corpus_holds_the_properties() {
        check_seeds("keys", 10, decode_keys);
    }

    #[test]
    fn is_subsequence_rejects_doubled_and_invented_bytes() {
        assert!(is_subsequence(b"ab", b"xaxb"));
        assert!(!is_subsequence(b"aab", b"ab"));
        assert!(!is_subsequence(b"c", b"ab"));
        assert!(is_subsequence(b"", b""));
    }

    #[test]
    fn every_flag_combination_builds_its_table() {
        for flags in 0..=255 {
            let keys = table(flags).unwrap_or_else(|| panic!("flags {flags}: no key table"));
            assert_eq!(keys.decodes_all(), flags & 0b10111 != 0, "flags {flags}");
            assert_eq!(keys.is_prefix(0x01), flags & 8 != 0, "flags {flags}");
        }
    }

    #[test]
    fn a_switch_client_binding_enters_the_named_table() {
        for entry in [&b"\x02T"[..], b"\x1b[17~"] {
            let keys = table(TABLES).expect("the tables flag builds a table");
            let mut run = Run::new(&keys, TABLES);
            run.feed(entry);
            run.feed(b"h");
            assert!(run.forwarded.is_empty(), "{entry:02x?}: h was typed text");
        }
    }

    #[test]
    fn a_switch_client_binding_leaves_the_named_table() {
        let keys = table(TABLES).expect("the tables flag builds a table");
        let mut run = Run::new(&keys, TABLES);
        run.feed(b"\x02Txh");
        assert_eq!(run.forwarded, b"h");
    }

    #[test]
    fn a_read_is_fed_on_under_the_table_a_key_in_it_switched_to() {
        let keys = table(TABLES).expect("the tables flag builds a table");
        let mut run = Run::new(&keys, TABLES);
        run.feed(b"\x02Th");
        assert_eq!(run.forwarded, b"");
    }

    /// The fuzz input that feeds each of `reads` under `flags`, with the clock
    /// moved past every deadline after it.
    fn jumping_between(flags: u8, reads: &[&[u8]]) -> Vec<u8> {
        let mut data = vec![flags];
        for read in reads {
            let len = u8::try_from(read.len()).expect("a short read");
            data.extend([0, len]);
            data.extend_from_slice(read);
            data.push(JUMP);
        }
        data
    }

    #[test]
    fn a_paste_begun_by_bytes_a_box_was_given_holds_the_properties() {
        for taker in 0..8 {
            let reads = [&b"\x1b[2"[..], b"00~hi\x1b[201~", b"x"];
            decode_keys(&jumping_between(taker << TAKER_SHIFT, &reads));
        }
    }

    #[test]
    fn pending_stays_bounded_over_a_long_csi() {
        let keys = table(4).expect("flags 4 build a table");
        let mut decoder = PrefixDecoder::default();
        let mut bytes = b"\x1b[<".to_vec();
        bytes.extend([b'1'; 1000]);
        decoder.feed(&bytes, Instant::now(), &keys);
        assert!(decoder.pending_len() <= MAX_PENDING);
        assert_eq!(MAX_PENDING, 72, "decode_keys' docs name this bound");
    }

    #[test]
    fn pending_len_counts_typed_bytes_and_csi_params() {
        let keys = table(4).expect("flags 4 build a table");
        let mut decoder = PrefixDecoder::default();
        let mut bytes = b"\x1b\x1b[<".to_vec();
        bytes.extend([b'1'; 30]);
        decoder.feed(&bytes, Instant::now(), &keys);
        assert_eq!(decoder.pending_len(), 34 + 31, "typed bytes plus params");
    }
}
