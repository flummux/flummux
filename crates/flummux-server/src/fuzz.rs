//! Test support for the `keys` fuzz target in `fuzz/`; not part of this
//! crate's supported API.
//!
//! The target decodes a client's input, which is untrusted, through the
//! prefix decoder under a key table the input picks: mouse decoding,
//! focus events, root bindings, a second prefix and a named key table the
//! input can enter and leave, each on or off; and with the decoder's
//! keys-only mode, which a `choose-tree` tree turns on, on or off. It feeds
//! the input in chunks, moves the clock, lets deadlines pass and resets the
//! decoder, as the input says, and checks that:
//!
//! - the bytes the decoder holds stay within a fixed bound after every step,
//!   however long the input;
//! - the bytes it gives the pane, in order across every feed, expiry and
//!   reset, are a subsequence of the input: none is invented or doubled;
//! - once a final expiry an hour after the last step has run, the pane has
//!   been given exactly the input when no input byte is a prefix byte, and
//!   either the table decodes nothing and keys-only is off, or the mouse is
//!   off and no key, mouse event or focus report was decoded.
//!
//! Outside those conditions the decoder consumes bytes on purpose, so the
//! last check does not apply: anything after the prefix, bound or not (as in
//! tmux), a bound root key, any key typed while keys-only is on, a key in a
//! named table, a focus report, and an SGR mouse report while the mouse is
//! on, malformed ones included.

use std::time::{Duration, Instant};

use flummux_protocol::fuzz::FuzzInput;

use crate::bindings::{Binding, KeyTable};
use crate::keys::{InputAction, MAX_PENDING, PrefixDecoder};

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
/// The flag that turns the decoder's keys-only mode on.
const KEYS_ONLY: u8 = 32;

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
/// root table (16); and the flag 32 turns the decoder's keys-only mode on.
/// Every other option is the default (prefix `C-b`). A key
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
/// - K2, nothing invented or doubled: the bytes given to the pane are not a
///   subsequence of the input;
/// - K3, nothing lost: the bytes given to the pane differ from the input
///   although no input byte is a prefix byte, and either the table decodes
///   nothing and keys-only is off, or the mouse is off and no key, mouse
///   event or focus report was decoded.
pub fn decode_keys(data: &[u8]) {
    let mut input = FuzzInput::new(data);
    let flags = input.byte();
    let Some(keys) = table(flags) else {
        return;
    };
    let mut run = Run::new(&keys, flags & KEYS_ONLY != 0);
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
    /// Whether the decoder's keys-only mode is on.
    keys_only: bool,
    decoder: PrefixDecoder,
    now: Instant,
    /// Every byte fed, in order.
    fed: Vec<u8>,
    /// Every byte forwarded to the pane, in order.
    forwarded: Vec<u8>,
    /// Whether a key, mouse event or focus report was decoded.
    decoded: bool,
}

impl<'a> Run<'a> {
    fn new(keys: &'a KeyTable, keys_only: bool) -> Self {
        let mut decoder = PrefixDecoder::default();
        decoder.set_keys_only(keys_only);
        Run {
            keys,
            keys_only,
            decoder,
            now: Instant::now(),
            fed: Vec::new(),
            forwarded: Vec::new(),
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
            let step = self.decoder.decode_next(rest, self.now, self.keys, false);
            self.decoder.take_prefix_press();
            self.act(step.actions);
            if step.done {
                break;
            }
            rest = rest.get(step.used..).unwrap_or_default();
        }
    }

    /// Records `actions`, then switches the decoder's table if one of them
    /// is a key bound to `switch-client`, as running it does.
    fn act(&mut self, actions: Vec<InputAction>) {
        let switch = actions.iter().find_map(|action| match action {
            InputAction::Key { key, table } => match &self.keys.get(*table, key)?.binding {
                Binding::SwitchClient(name) => self.keys.table_named(name),
                _ => None,
            },
            _ => None,
        });
        self.record(actions);
        if let Some(table) = switch {
            self.decoder.switch_table(table);
        }
    }

    fn record(&mut self, actions: Vec<InputAction>) {
        for action in actions {
            match action {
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
        let no_prefix = !self.fed.iter().any(|&byte| self.keys.is_prefix(byte));
        let decodes_all = self.keys.decodes_all() || self.keys_only;
        let nothing_consumed = !decodes_all || (!self.keys.mouse() && !self.decoded);
        if no_prefix && nothing_consumed {
            assert_eq!(
                self.forwarded, self.fed,
                "K3: the pane was not given the input as typed"
            );
        }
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

    use super::{Run, TABLES, decode_keys, is_subsequence, table};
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
        for flags in 0..64 {
            let keys = table(flags).unwrap_or_else(|| panic!("flags {flags}: no key table"));
            assert_eq!(keys.decodes_all(), flags & 0b10111 != 0, "flags {flags}");
            assert_eq!(keys.is_prefix(0x01), flags & 8 != 0, "flags {flags}");
        }
    }

    #[test]
    fn a_switch_client_binding_enters_the_named_table() {
        for entry in [&b"\x02T"[..], b"\x1b[17~"] {
            let keys = table(TABLES).expect("the tables flag builds a table");
            let mut run = Run::new(&keys, false);
            run.feed(entry);
            run.feed(b"h");
            assert!(run.forwarded.is_empty(), "{entry:02x?}: h was typed text");
        }
    }

    #[test]
    fn a_switch_client_binding_leaves_the_named_table() {
        let keys = table(TABLES).expect("the tables flag builds a table");
        let mut run = Run::new(&keys, false);
        run.feed(b"\x02Txh");
        assert_eq!(run.forwarded, b"h");
    }

    #[test]
    fn a_read_is_fed_on_under_the_table_a_key_in_it_switched_to() {
        let keys = table(TABLES).expect("the tables flag builds a table");
        let mut run = Run::new(&keys, false);
        run.feed(b"\x02Th");
        assert_eq!(run.forwarded, b"");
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
