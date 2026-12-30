//! Test support for the `keys` fuzz target in `fuzz/`; not part of this
//! crate's supported API.
//!
//! The target decodes a client's input, which is untrusted, through the
//! prefix decoder under a key table the input picks: mouse decoding,
//! focus events, root bindings, a second prefix and a named key table the
//! input can enter and leave, each on or off; and with the keys taken by
//! a pane, a dead pane that a key closes, the pane numbers, a warning's box or
//! one of the kinds of floating box, some of which go after one key. It feeds
//! the input in chunks, moves the clock, lets deadlines pass, resets the
//! decoder, has it expect mouse or focus reports and puts copy mode's tables
//! in place of the root table and back, as the input says, and checks that:
//!
//! - the bytes the decoder holds stay within a fixed bound after every step,
//!   however long the input;
//! - the bytes it gives the pane, in order across every feed, expiry and
//!   reset, are a subsequence of the input, and so are the bytes typed that
//!   it gives what covers the pane: none is invented or doubled. The two are
//!   apart because a paste whose first bytes went to a box as a key given up
//!   on still reaches the pane whole;
//! - once a final expiry an hour after the last step has run, the pane has
//!   been given exactly the input when no input byte is a prefix byte, copy
//!   mode was never entered, and
//!   either the table decodes nothing, neither mouse nor focus reports were
//!   ever expected and a live pane takes the keys, or the mouse is off and
//!   its reports never expected, no key, mouse event or focus report was
//!   decoded and nothing covering the pane was given bytes;
//! - the input fed in its chunks and fed one byte at a time, at the same
//!   instants, decodes to the same keys, mouse events, focus reports and
//!   bytes typed, in the same order: how a client's reads split never
//!   changes what its keys do.
//!
//! Outside the conditions of the third check the decoder consumes bytes on
//! purpose, so that check does not apply: anything after the prefix, bound
//! or not (as in tmux), a bound root key, any key typed while something that
//! covers the pane takes it, a key in a named table, a focus report, and an
//! SGR mouse report while the mouse is on or its reports are expected,
//! malformed ones included.

use std::time::{Duration, Instant};

use flummux_protocol::fuzz::FuzzInput;

use crate::bindings::{Binding, KeyTable, TableId};
use crate::format::Reading;
use crate::keys::{BoxKind, InputAction, MAX_PENDING, PrefixDecoder, Reports, Taker, Under};

/// The op that resets the decoder.
const RESET: u8 = 0xFF;
/// The op that moves the clock [`JUMP_BY`] and lets deadlines pass.
const JUMP: u8 = 0xFE;
/// The op that has the decoder expect mouse reports from then on.
const EXPECT_MOUSE: u8 = 0xFD;
/// The op that puts the next base table in place: `copy-mode` for the root
/// table, `copy-mode-vi` for that, then the root table again.
const NEXT_BASE: u8 = 0xFC;
/// The op that has the decoder expect focus reports from then on.
const EXPECT_FOCUS: u8 = 0xFB;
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
/// The `[root-bindings]` entries the [`TABLES`] flag adds: two ways into
/// the key table `t` without the prefix, `F6` and `[`, the byte after
/// `Escape` in a start bracket.
const TABLES_ROOT_KEY: &str = "F6 = \"switch-client -T t\"\n\"[\" = \"switch-client -T t\"\n";
/// What the [`TABLES`] flag adds besides [`TABLES_ROOT_KEY`]: `T` after the
/// prefix enters the key table `t`, which repeats `h`, binds `Escape` and
/// `M-x` (which stays in `t`) and leaves for the root table with `x` or
/// with `2`, the byte after `[` in a start bracket.
const TABLES_BINDINGS: &str = "[bindings]\nT = \"switch-client -T t\"\n[key-tables.t]\nh = { command = \"next-window\", repeat = true }\nEscape = \"last-window\"\n\"M-x\" = \"switch-client -T t\"\nx = \"switch-client -T root\"\n2 = \"switch-client -T root\"\n";

/// Test support: the body of the `keys` fuzz target, also run over the seed
/// corpus by this module's seed test; the crate itself does not call it.
///
/// Reads `data` as `flags op*`. The bits of `flags` turn on mouse decoding
/// (1), focus events (2), `[root-bindings]` for `M-x` and `F5` (4),
/// `prefix2 = "C-a"` (8) and a key table `t` entered with the prefix and `T`,
/// or with `F6` or `[`, in which keys repeat, switch to `t` again or switch
/// to the root table (16), so that `[` and `2` of a start bracket given back
/// switch twice. The top three bits, read as a number, choose what takes
/// the keys: the pane (0), a tree (1), a dead pane that a key closes (2), the
/// pane numbers (3), a box that takes a line of text (4), a box that asks (5),
/// or a warning's box (6) or the pane numbers (7) until the
/// first thing typed, then the pane. Every other option is the default (prefix
/// `C-b`). A key bound to `switch-client` switches the decoder's table as
/// the server does, and the rest of its read is decoded after that. Every
/// op is run twice, once as it is and once with its bytes fed one at a
/// time.
/// The ops are:
///
/// - `0xFF` resets the decoder;
/// - `0xFE` moves the clock 10 s on and lets every deadline due pass;
/// - `0xFD` has the decoder expect mouse reports, as it does once the
///   client's terminal was asked for them;
/// - `0xFC` puts the next base table in place, as entering and leaving copy
///   mode does: the root table at first, then `copy-mode`, `copy-mode-vi` and
///   the root table again;
/// - `0xFB` has the decoder expect focus reports, as it does once the
///   client's terminal was asked for them;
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
///   although no input byte is a prefix byte, copy mode was never entered,
///   and either the table decodes
///   nothing, neither mouse nor focus reports were ever expected and a live
///   pane takes the keys, or the mouse is off and its reports never expected,
///   no key, mouse event or focus report was decoded and nothing covering the
///   pane was given bytes;
/// - K4, split alike: after an op, what the input decoded to differs
///   between the run fed whole chunks and the run fed one byte at a time.
///   The bytes forwarded, pasted or given to what covers the pane count as
///   one run of typed bytes, since where a bracket splits decides which of
///   them count as pasted.
pub fn decode_keys(data: &[u8]) {
    let mut input = FuzzInput::new(data);
    let flags = input.byte();
    let Some(keys) = table(flags) else {
        return;
    };
    let mut whole = Run::new(&keys, flags);
    let mut split = Run::new(&keys, flags).byte_by_byte();
    while !input.is_empty() {
        let op = Op::read(&mut input);
        whole.apply(op);
        split.apply(op);
        check_split(&mut whole, &mut split);
    }
    whole.finish();
    split.finish();
    check_split(&mut whole, &mut split);
}

/// K4, then forgets what both runs decoded so far: equal logs stay equal
/// whatever comes after them, so the check costs no more than the input.
fn check_split(whole: &mut Run<'_>, split: &mut Run<'_>) {
    assert_eq!(
        whole.log, split.log,
        "K4: the same bytes decoded differently when split"
    );
    whole.log.clear();
    split.log.clear();
}

/// One op of a fuzz input (see [`decode_keys`]).
#[derive(Debug, Clone, Copy)]
enum Op<'a> {
    /// Reset the decoder.
    Reset,
    /// Move the clock [`JUMP_BY`] on and let every deadline due pass.
    Jump,
    /// Have the decoder expect mouse reports.
    ExpectMouse,
    /// Have the decoder expect focus reports.
    ExpectFocus,
    /// Put the next base table in place (see [`NEXT_BASE`]).
    NextBase,
    /// Move the clock `ms` milliseconds on, let a deadline due pass, then
    /// feed `bytes`.
    Feed { ms: u8, bytes: &'a [u8] },
}

impl<'a> Op<'a> {
    /// Reads the next op of `input`, which is not empty.
    fn read(input: &mut FuzzInput<'a>) -> Op<'a> {
        match input.byte() {
            RESET => Op::Reset,
            JUMP => Op::Jump,
            EXPECT_MOUSE => Op::ExpectMouse,
            EXPECT_FOCUS => Op::ExpectFocus,
            NEXT_BASE => Op::NextBase,
            ms => {
                let len = usize::from(input.byte());
                Op::Feed {
                    ms,
                    bytes: input.take(len),
                }
            }
        }
    }
}

/// One run of the decoder over a fuzz input, and what it has done so far.
struct Run<'a> {
    keys: &'a KeyTable,
    /// The base table, and what takes the keys.
    under: Under,
    /// What takes the keys once something was typed.
    next_taker: Taker,
    /// What took the keys at the start: anything but the pane has every
    /// byte decoded.
    first_taker: Taker,
    /// The reports the decoder was told to expect.
    expects: Reports,
    /// Whether the base table was ever one of copy mode's, which gives the
    /// pane no typing.
    copied: bool,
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
    /// How many bytes of a fed chunk are decoded as one read: all of them,
    /// or one at a time.
    read_len: usize,
    /// What was decoded since K4 last checked it, with the bytes forwarded,
    /// pasted or given to what covers the pane joined into one `Forward`
    /// for each run of them.
    log: Vec<InputAction>,
}

impl<'a> Run<'a> {
    fn new(keys: &'a KeyTable, flags: u8) -> Self {
        let (taker, next_taker) = takers(flags);
        Run {
            keys,
            under: Under {
                base: TableId::ROOT,
                taker,
            },
            next_taker,
            first_taker: taker,
            expects: Reports::default(),
            copied: false,
            decoder: PrefixDecoder::default(),
            now: Instant::now(),
            fed: Vec::new(),
            forwarded: Vec::new(),
            covered: Vec::new(),
            decoded: false,
            read_len: usize::MAX,
            log: Vec::new(),
        }
    }

    /// This run, feeding each chunk one byte at a time.
    fn byte_by_byte(self) -> Self {
        Run {
            read_len: 1,
            ..self
        }
    }

    /// Runs `op`, then checks K1.
    fn apply(&mut self, op: Op<'_>) {
        match op {
            Op::Reset => {
                let actions = self.decoder.reset();
                self.record(actions);
            }
            Op::Jump => {
                self.now += JUMP_BY;
                self.expire();
            }
            Op::ExpectMouse => {
                self.decoder.expect_mouse();
                self.expects.mouse = true;
            }
            Op::ExpectFocus => {
                self.decoder.expect_focus();
                self.expects.focus = true;
            }
            Op::NextBase => {
                self.under.base = match self.under.base {
                    TableId::ROOT => TableId::COPY_MODE,
                    TableId::COPY_MODE => TableId::COPY_MODE_VI,
                    _ => TableId::ROOT,
                };
                self.copied = true;
            }
            Op::Feed { ms, bytes } => {
                self.now += Duration::from_millis(u64::from(ms));
                if self.decoder.deadline().is_some_and(|due| due <= self.now) {
                    self.expire();
                }
                self.feed(bytes);
            }
        }
        self.check_pending();
    }

    /// Runs the final expiry, then checks K1, K2 and K3.
    fn finish(&mut self) {
        self.now += FINAL_EXPIRY;
        self.expire();
        self.check_pending();
        self.check_output();
    }

    fn feed(&mut self, bytes: &[u8]) {
        self.fed.extend_from_slice(bytes);
        if bytes.is_empty() {
            self.run_read(bytes);
        }
        for read in bytes.chunks(self.read_len) {
            self.run_read(read);
        }
    }

    fn expire(&mut self) {
        self.run_read(&[]);
    }

    /// Decodes `bytes` a step at a time, acting on each step before the next,
    /// as the server does.
    fn run_read(&mut self, bytes: &[u8]) {
        let mut rest = bytes;
        loop {
            let step = self
                .decoder
                .decode_next(rest, self.now, self.keys, self.under);
            self.act(step.actions);
            if step.done {
                break;
            }
            rest = rest.get(step.used..).unwrap_or_default();
        }
    }

    /// Records `actions` and has their keys run, then switches the decoder's
    /// table if one of them is a key bound to `switch-client`, as running it
    /// does. Something typed takes away a taker that goes; a box that goes
    /// hands what the decoder holds on to the pane, as the server's does.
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
        if typed && self.under.taker != self.next_taker {
            if matches!(self.under.taker, Taker::Box { .. }) {
                self.decoder.hand_on(self.next_taker);
            }
            self.under.taker = self.next_taker;
        }
        if let Some(table) = switch {
            self.decoder.switch_table(table);
        }
    }

    fn record(&mut self, actions: Vec<InputAction>) {
        for action in actions {
            self.log(&action);
            match action {
                InputAction::Forward(bytes) if self.under.taker.covers_pane() => {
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

    /// Adds `action` to [`Run::log`].
    fn log(&mut self, action: &InputAction) {
        match action {
            InputAction::Forward(bytes) | InputAction::Paste { bytes, .. } => {
                if let Some(InputAction::Forward(run)) = self.log.last_mut() {
                    run.extend_from_slice(bytes);
                } else {
                    self.log.push(InputAction::Forward(bytes.clone()));
                }
            }
            InputAction::Key { .. } | InputAction::Mouse(_) | InputAction::Focus(_) => {
                self.log.push(action.clone());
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
        let decodes_all =
            self.keys.decodes_all() || self.first_taker != Taker::Pane || self.expects.any();
        let reads_mouse = self.keys.mouse() || self.expects.mouse;
        let nothing_consumed =
            !decodes_all || (!reads_mouse && !self.decoded && self.covered.is_empty());
        if no_prefix && !self.copied && nothing_consumed {
            assert_eq!(
                self.forwarded, self.fed,
                "K3: the pane was not given the input as typed"
            );
        }
    }
}

/// What takes the keys for `flags` (see [`decode_keys`]), and what does once
/// something was typed.
fn takers(flags: u8) -> (Taker, Taker) {
    let shown = |kind| Taker::Box { nth: 1, kind };
    let first = match flags >> TAKER_SHIFT {
        0 => Taker::Pane,
        1 => shown(BoxKind::Unprefixed),
        2 => Taker::ClosingPane,
        4 => shown(BoxKind::Every),
        5 => shown(BoxKind::Named),
        6 => return (shown(BoxKind::AnyCloses), Taker::Pane),
        7 => return (Taker::Numbers { nth: 1 }, Taker::Pane),
        _ => Taker::Numbers { nth: 1 },
    };
    (first, first)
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
    KeyTable::from_specs(&config.options, &tables, &specs, &mut Reading::default()).ok()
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

    use super::{
        EXPECT_FOCUS, JUMP, JUMP_BY, NEXT_BASE, Op, Run, TABLES, TAKER_SHIFT, decode_keys,
        is_subsequence, table,
    };
    use crate::keys::{MAX_PENDING, PrefixDecoder};

    #[test]
    fn the_seed_corpus_holds_the_properties() {
        check_seeds("keys", 10, decode_keys);
    }

    #[test]
    fn expected_focus_reports_hold_the_properties() {
        decode_keys(&[&[0, EXPECT_FOCUS, 0, 5][..], b"a\x1b[Ib"].concat());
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

    #[test]
    fn copy_mode_reads_keys_in_its_table_until_the_root_table_is_back() {
        let keys = table(0).expect("no flags build a table");
        let mut run = Run::new(&keys, 0);
        run.apply(Op::NextBase);
        run.feed(b"zq");
        assert!(run.decoded, "`q` is a key of copy mode");
        assert_eq!(run.forwarded, b"", "`z`, bound to nothing, is dropped");
        run.apply(Op::NextBase);
        run.apply(Op::NextBase);
        run.feed(b"z");
        assert_eq!(run.forwarded, b"z");
    }

    #[test]
    fn a_base_table_changed_part_way_through_a_sequence_holds_the_properties() {
        let paste = b"\x1b[200~hi\x1b[201~";
        for flags in 0..=255 {
            for cut in 1..6 {
                for wait in [&[][..], &[JUMP]] {
                    let mut data = vec![flags];
                    for part in [&paste[..cut], &paste[cut..], b"j\x1b", b"[A"] {
                        data.extend([0, u8::try_from(part.len()).expect("a short read")]);
                        data.extend_from_slice(part);
                        data.push(NEXT_BASE);
                        data.extend(wait);
                    }
                    decode_keys(&data);
                }
            }
        }
    }

    #[test]
    fn a_bracket_given_back_is_acted_on_key_by_key() {
        let keys = table(TABLES).expect("the tables flag builds a table");
        let mut run = Run::new(&keys, TABLES);
        run.feed(b"\x02\x1b");
        run.now += JUMP_BY;
        run.expire();
        run.feed(b"[2x");
        assert_eq!(run.forwarded, b"x", "`[` and `2` each switched the table");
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
    fn a_chunk_fed_byte_by_byte_decodes_the_same() {
        let reads = [
            &b"\x02Th"[..],
            b"\x1b[200~x\x1b[201~",
            b"\x1b[1;5A\x1b",
            b"\xc3x",
            b"[2x",
            b"[2x",
        ];
        for flags in 0..=255 {
            decode_keys(&jumping_between(flags, &reads));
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
