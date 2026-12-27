//! Keys decoded while the client's base table is one of copy mode's, which
//! takes the place of the root table.

use super::paste::pasted;
use super::*;
use crate::keys::paste::PASTE_START;
use crate::testing::key_table;

const VI: TableId = TableId::COPY_MODE_VI;

/// The default bindings, with an `escape-time` of 10 ms.
fn keys() -> KeyTable {
    key_table("C-b", "none", 10, &[])
}

/// The default bindings and `Up` bound in the root table, so that every
/// byte is decoded under it.
fn with_root_up() -> KeyTable {
    key_table(
        "C-b",
        "none",
        10,
        &[(Table::Root, "Up", "new-window", false)],
    )
}

/// The default bindings and `[` bound in `copy-mode-vi`.
fn with_vi_bracket() -> KeyTable {
    key_table(
        "C-b",
        "none",
        10,
        &[(Table::CopyModeVi, "[", "send -X cursor-up", false)],
    )
}

/// A decoder whose base table is `copy-mode-vi`.
fn in_vi() -> PrefixDecoder {
    let mut decoder = PrefixDecoder::default();
    decoder.set_base(VI);
    decoder
}

#[test]
fn a_key_bound_in_the_base_is_a_key_of_the_base() {
    let keys = keys();
    assert_eq!(in_vi().feed(b"j", t0(), &keys), [key_in("j", VI)]);
    assert_eq!(in_vi().feed(b"\x1b[A", t0(), &keys), [key_in("Up", VI)]);
}

#[test]
fn an_unbound_key_in_a_copy_base_is_dropped() {
    let keys = keys();
    assert_eq!(in_vi().feed(b"z", t0(), &keys), []);
    assert_eq!(in_vi().feed(b"\x1b[24~", t0(), &keys), [], "F12");
    let mut d = in_vi();
    assert_eq!(d.feed(b"\x1b[1", t0(), &keys), []);
    assert_eq!(d.expire(ms(20), &keys), [], "a key cut off is not typed");
}

#[test]
fn an_unbound_key_in_a_copy_base_is_still_a_use() {
    let keys = keys();
    let mut d = in_vi();
    let dropped = d.decode_next(b"z", t0(), &keys, d.under());
    assert_eq!(dropped.actions, []);
    assert!(dropped.activity.used);
    let mut d = in_vi();
    for (bytes, at) in [(&b"\x1b[1"[..], t0()), (b"", ms(20))] {
        let cut_off = d.decode_next(bytes, at, &keys, d.under());
        assert_eq!(cut_off.actions, []);
        assert!(!cut_off.activity.used, "a key cut off is not a use");
    }
}

#[test]
fn the_prefix_still_wins_in_a_copy_base() {
    assert_eq!(in_vi().feed(b"\x02c", t0(), &keys()), [key("c")]);
}

/// A decoder in `copy-mode-vi` after a lone Escape, held for
/// `escape-time`, ended as a key at 20 ms.
fn after_escape(keys: &KeyTable) -> PrefixDecoder {
    let mut d = in_vi();
    assert_eq!(d.feed(b"\x1b", t0(), keys), []);
    assert_eq!(d.expire(ms(20), keys), [key_in("Escape", VI)]);
    d
}

#[test]
fn a_held_escape_is_a_key_of_the_base() {
    after_escape(&keys());
}

#[test]
fn a_paste_in_a_copy_base_reaches_the_pane() {
    let paste = b"\x1b[200~hi\x1b[201~";
    assert_eq!(in_vi().feed(paste, t0(), &keys()), [pasted(paste)]);
}

#[test]
fn a_repeat_window_falls_back_to_the_base() {
    let keys = keys();
    let mut d = in_vi();
    assert_eq!(d.feed(b"\x02\x1b[1;5A", t0(), &keys), [key("C-Up")]);
    assert_eq!(d.feed(b"j", ms(1), &keys), [key_in("j", VI)]);
    assert_eq!(d.feed(b"z", ms(2), &keys), []);
}

#[test]
fn a_reset_keeps_the_base() {
    let keys = keys();
    let mut d = in_vi();
    assert_eq!(d.feed(b"\x1b[1", t0(), &keys), []);
    assert_eq!(
        d.reset(),
        [],
        "what was typed of a copy-mode key is not typed"
    );
    assert_eq!(d.feed(b"j", t0(), &keys), [key_in("j", VI)]);
}

#[test]
fn copy_tables_resolve_by_name() {
    let keys = key_table(
        "C-b",
        "none",
        10,
        &[(Table::Named("t".into()), "h", "new-window", false)],
    );
    assert_eq!(keys.table_named("copy-mode"), Some(TableId::COPY_MODE));
    assert_eq!(keys.table_named("copy-mode-vi"), Some(VI));
    let t = keys.table_named("t").expect("declared");
    let builtin = [TableId::PREFIX, TableId::ROOT, TableId::COPY_MODE, VI];
    assert!(!builtin.contains(&t), "{t:?}");
}

#[test]
fn a_key_begun_before_the_base_changes_ends_in_the_table_it_began_in() {
    let keys = with_root_up();
    let mut d = PrefixDecoder::default();
    assert_eq!(d.feed(b"\x1b[", t0(), &keys), []);
    d.set_base(VI);
    assert_eq!(d.feed(b"A", ms(1), &keys), [key_in("Up", TableId::ROOT)]);
    assert_eq!(d.feed(b"j", ms(2), &keys), [key_in("j", VI)]);

    drop(up_typed_as_copy_mode_ends(&keys));
}

/// A decoder that read `Up` as a key of `copy-mode-vi`, where it began,
/// though the root table took that one's place half way.
fn up_typed_as_copy_mode_ends(keys: &KeyTable) -> PrefixDecoder {
    let mut d = in_vi();
    assert_eq!(d.feed(b"\x1b[", t0(), keys), []);
    d.set_base(TableId::ROOT);
    assert_eq!(d.feed(b"A", ms(1), keys), [key_in("Up", VI)]);
    d
}

#[test]
fn the_rest_of_a_broken_start_bracket_is_read_as_keys_of_a_copy_base() {
    let keys = keys();
    let mut d = after_escape(&keys);
    assert_eq!(d.feed(b"[z", ms(21), &keys), [], "nothing reaches the pane");

    let keys = with_vi_bracket();
    let mut d = after_escape(&keys);
    assert_eq!(
        d.feed(b"[j", ms(21), &keys),
        [key_in("[", VI), key_in("j", VI)]
    );
}

/// The default bindings under the second prefix `[`, with `2` bound in
/// the prefix table.
fn with_bracket_prefix2() -> KeyTable {
    key_table("C-b", "[", 10, &[(Table::Prefix, "2", "new-window", false)])
}

#[test]
fn the_rest_of_a_broken_start_bracket_keeps_the_prefix_it_pressed() {
    let keys = with_bracket_prefix2();
    let mut d = after_escape(&keys);
    assert_eq!(d.feed(b"[2", ms(21), &keys), [], "held as a start bracket");
    assert_eq!(
        d.feed(b"j", ms(22), &keys),
        [key("2"), key_in("j", VI)],
        "read as `[2j` typed after the Escape"
    );

    let mut d = after_escape(&keys);
    assert_eq!(d.feed(b"[2", ms(21), &keys), []);
    let due = d.deadline().expect("the held bytes have a deadline");
    assert_eq!(d.expire(due, &keys), [key("2")], "given up on");
}

/// `actions` with each run of bytes forwarded together made one action,
/// so that how a decode was split across passes does not show.
fn coalesced(actions: Vec<InputAction>) -> Vec<InputAction> {
    let mut out: Vec<InputAction> = Vec::new();
    for action in actions {
        match (out.last_mut(), action) {
            (Some(InputAction::Forward(had)), InputAction::Forward(more)) => had.extend(more),
            (_, action) => out.push(action),
        }
    }
    out
}

/// What `d` does with `owed`, read at 21 ms, and then `next`, read at 22
/// ms or, when `given_up`, at 60 ms once `escape-time` has run out: the
/// actions for `owed` alone, then those after it, coalesced with them, and
/// what a `j` read after them is.
fn owed_then(
    keys: &KeyTable,
    d: &mut PrefixDecoder,
    owed: &[u8],
    next: u8,
    given_up: bool,
) -> (Vec<InputAction>, Vec<InputAction>, Vec<InputAction>) {
    let first = d.feed(owed, ms(21), keys);
    let mut actions = first.clone();
    let at = if given_up { ms(60) } else { ms(22) };
    if given_up {
        actions.extend(d.expire(at, keys));
    }
    actions.extend(d.feed(&[next], at, keys));
    (first, coalesced(actions), d.feed(b"j", ms(100), keys))
}

/// A decoder under `base` after a lone Escape, read at 0 ms, ended at 20
/// ms, if it ended as a key, so that the bytes of a start bracket after it
/// are held.
fn escape_ended_as_key(keys: &KeyTable, base: TableId) -> Option<PrefixDecoder> {
    let mut d = PrefixDecoder::default();
    d.set_base(base);
    let forwarded = |actions: Vec<InputAction>| {
        actions
            .iter()
            .any(|action| matches!(action, InputAction::Forward(_)))
    };
    let typed = forwarded(d.feed(b"\x1b", t0(), keys)) || forwarded(d.expire(ms(20), keys));
    (!typed).then_some(d)
}

#[test]
fn bytes_given_back_from_a_broken_start_bracket_decode_as_if_typed_fresh() {
    let escape_at_root = key_table(
        "C-b",
        "[",
        10,
        &[
            (Table::Root, "Escape", "new-window", false),
            (Table::Prefix, "2", "new-window", false),
        ],
    );
    let mut checked = 0;
    for keys in [keys(), with_bracket_prefix2(), escape_at_root] {
        for base in [TableId::ROOT, VI] {
            for seen in 2..PASTE_START.len() {
                let owed = &PASTE_START[1..seen];
                for next in [b'j', b'x', b'2', b'0', b'[', 0x02] {
                    for given_up in [false, true] {
                        let Some(mut held) = escape_ended_as_key(&keys, base) else {
                            continue;
                        };
                        if PASTE_START[seen] == next {
                            continue;
                        }
                        let what = format!("{base:?}, owed {owed:?}, next {next}, {given_up}");
                        let (first, replayed, after) =
                            owed_then(&keys, &mut held, owed, next, given_up);
                        assert_eq!(first, [], "{what}: held as a start bracket");
                        let mut fresh = PrefixDecoder::default();
                        fresh.set_base(base);
                        let (_, typed, typed_after) =
                            owed_then(&keys, &mut fresh, owed, next, given_up);
                        assert_eq!((replayed, after), (typed, typed_after), "{what}");
                        checked += 1;
                    }
                }
            }
        }
    }
    assert!(checked > 100, "{checked} runs held a start bracket");
}

#[test]
fn a_byte_that_cuts_off_a_root_key_is_read_in_the_base_set_meanwhile() {
    let keys = with_root_up();
    let mut d = PrefixDecoder::default();
    assert_eq!(d.feed(b"\xc3", t0(), &keys), []);
    d.set_base(VI);
    assert_eq!(
        d.feed(b"j", ms(1), &keys),
        [forward(b"\xc3"), key_in("j", VI)]
    );
}

/// The default bindings and `[` bound in `copy-mode-vi`, with a decoder
/// that forwarded a lone Escape under the root table before its base
/// was set to `copy-mode-vi`.
fn escape_forwarded_then_vi() -> (KeyTable, PrefixDecoder) {
    let keys = with_vi_bracket();
    let mut d = PrefixDecoder::default();
    assert_eq!(d.feed(b"\x1b", t0(), &keys), [forward(b"\x1b")]);
    d.set_base(VI);
    (keys, d)
}

#[test]
fn the_rest_of_a_start_bracket_begun_under_the_root_reaches_the_pane_in_a_copy_base() {
    let (keys, mut d) = escape_forwarded_then_vi();
    assert_eq!(
        d.feed(b"[j", ms(1), &keys),
        [forward(b"["), key_in("j", VI)],
        "the byte that breaks the bracket off is the first read in copy mode"
    );

    let (keys, mut d) = escape_forwarded_then_vi();
    assert_eq!(d.feed(b"[", ms(1), &keys), [forward(b"[")]);
    assert_eq!(d.expire(ms(20), &keys), []);
    assert_eq!(d.feed(b"j", ms(21), &keys), [key_in("j", VI)]);
}

/// [`escape_forwarded_then_vi`], with the bracket's `[` fed at 1 ms and
/// `escape-time` run out at 20 ms.
fn bracket_waits() -> (KeyTable, PrefixDecoder) {
    let (keys, mut d) = escape_forwarded_then_vi();
    assert_eq!(d.feed(b"[", ms(1), &keys), [forward(b"[")]);
    assert_eq!(d.expire(ms(20), &keys), []);
    (keys, d)
}

#[test]
fn a_start_bracket_begun_under_the_root_pastes_after_a_timeout_in_a_copy_base() {
    let (keys, mut d) = bracket_waits();
    assert_eq!(
        d.feed(b"200~hi\x1b[201~", ms(21), &keys),
        [pasted(b"200~hi\x1b[201~")]
    );
    assert_eq!(d.feed(b"j", ms(22), &keys), [key_in("j", VI)]);
}

#[test]
fn a_start_bracket_begun_under_the_root_reaches_the_pane_whole_after_two_timeouts() {
    let (keys, mut d) = bracket_waits();
    d.set_base(TableId::ROOT);
    assert_eq!(d.feed(b"2", ms(21), &keys), [forward(b"2")]);
    assert_eq!(d.expire(ms(40), &keys), []);
    assert_eq!(
        d.feed(b"00~hi\x1b[201~", ms(41), &keys),
        [pasted(b"00~hi\x1b[201~")]
    );
}

#[test]
fn a_start_bracket_begun_under_the_root_completes_after_a_timeout_in_a_copy_base() {
    let (keys, mut d) = escape_forwarded_then_vi();
    assert_eq!(d.feed(b"[200", ms(1), &keys), [forward(b"[200")]);
    assert_eq!(d.expire(ms(20), &keys), []);
    assert_eq!(
        d.feed(b"~hi\x1b[201~", ms(21), &keys),
        [pasted(b"~hi\x1b[201~")]
    );
}

#[test]
fn a_start_bracket_begun_under_the_root_and_broken_off_is_not_read_again() {
    let (keys, mut d) = bracket_waits();
    assert_eq!(
        d.feed(b"2j", ms(21), &keys),
        [forward(b"2"), key_in("j", VI)]
    );
}

#[test]
fn a_start_bracket_read_as_keys_of_a_copy_base_is_not_completed_after_it() {
    let keys = keys();
    let mut d = in_vi();
    assert_eq!(d.feed(b"\x1b[200", t0(), &keys), []);
    d.set_base(TableId::ROOT);
    assert_eq!(d.expire(ms(20), &keys), [], "dropped as a copy-mode key");
    assert_eq!(
        d.feed(b"~hi", ms(21), &keys),
        [forward(b"~hi")],
        "no paste begins without the bracket the pane never had"
    );
}

#[test]
fn a_start_bracket_after_an_escape_key_is_typed_text_once_its_rest_times_out() {
    let keys = keys();
    let mut d = after_escape(&keys);
    d.set_base(TableId::ROOT);
    assert_eq!(d.feed(b"[", ms(21), &keys), [], "held until it is known");
    let due = d.deadline().expect("the held byte has a deadline");
    assert_eq!(d.expire(due, &keys), [forward(b"[")]);
    let rest = b"200~hi\x1b[201~";
    assert_eq!(d.feed(rest, due, &keys), [forward(rest)], "no paste begins");
}

#[test]
fn a_start_bracket_begun_under_the_root_still_pastes_in_a_copy_base() {
    let (keys, mut d) = escape_forwarded_then_vi();
    let rest = b"[200~hi\x1b[201~";
    assert_eq!(d.feed(rest, ms(1), &keys), [pasted(rest)]);
}

#[test]
fn an_escape_before_a_paste_in_a_copy_base_is_not_typed() {
    let paste = b"\x1b[200~hi\x1b[201~";
    let mut input = b"\x1b".to_vec();
    input.extend(paste);
    assert_eq!(in_vi().feed(&input, t0(), &keys()), [pasted(paste)]);
}

/// The input every enumerated run feeds: a paste with its brackets.
const RUN: &[u8] = b"\x1b[200~hi\x1b[201~";

/// [`RUN`] cut into reads after each byte of its start bracket whose bit is
/// set in `cuts`, the start bracket's first byte being bit 0.
fn cut_run(cuts: u32) -> Vec<&'static [u8]> {
    let mut reads = Vec::new();
    let mut from = 0;
    for end in 1..PASTE_START.len() {
        if cuts & (1 << (end - 1)) != 0 {
            reads.push(&RUN[from..end]);
            from = end;
        }
    }
    reads.push(&RUN[from..]);
    reads
}

/// The base table read `read` of a run is fed under: `copy-mode-vi` when
/// its bit is set in `vi`.
fn base_of(vi: u32, read: usize) -> TableId {
    if vi & (1 << read) == 0 {
        TableId::ROOT
    } else {
        VI
    }
}

/// Feeds `reads` to a fresh decoder, 1 ms apart, setting the base table
/// before each as `vi` says, and running `escape-time` out after each whose
/// bit is set in `waits`. Returns every action and the decoder.
fn feed_run(
    keys: &KeyTable,
    reads: &[&[u8]],
    vi: u32,
    waits: u32,
) -> (Vec<InputAction>, PrefixDecoder) {
    let mut d = PrefixDecoder::default();
    let mut now = t0();
    let mut actions = Vec::new();
    for (read, bytes) in reads.iter().enumerate() {
        d.set_base(base_of(vi, read));
        actions.extend(d.feed(bytes, now, keys));
        if waits & (1 << read) != 0 {
            now += Duration::from_millis(20);
            actions.extend(d.expire(now, keys));
        }
        now += Duration::from_millis(1);
    }
    (actions, d)
}

/// Every way of cutting [`RUN`] and of setting the base before each read,
/// with the cuts and the base bits, under a table whose root binds nothing
/// and one whose root binds a key, so that every byte is decoded.
fn every_run(check: impl Fn(&KeyTable, &[&[u8]], u32, String)) {
    for keys in [keys(), with_root_up()] {
        for cuts in 0..1 << (PASTE_START.len() - 1) {
            let reads = cut_run(cuts);
            for vi in 0..1 << reads.len() {
                let what = format!(
                    "decodes all: {}, reads {reads:?}, vi {vi:b}",
                    keys.decodes_all()
                );
                check(&keys, &reads, vi, what);
            }
        }
    }
}

#[test]
fn a_paste_whose_reads_come_within_escape_time_reaches_the_pane_whole() {
    every_run(|keys, reads, vi, what| {
        let (actions, mut d) = feed_run(keys, reads, vi, 0);
        let pane: Vec<u8> = actions
            .iter()
            .flat_map(|action| match action {
                InputAction::Forward(bytes) | InputAction::Paste { bytes, .. } => bytes.clone(),
                other => panic!("{what}: {other:?} is not for the pane"),
            })
            .collect();
        assert_eq!(pane, RUN, "{what}");
        let last = base_of(vi, reads.len() - 1);
        d.set_base(last);
        let after = if last == VI {
            key_in("j", VI)
        } else {
            forward(b"j")
        };
        assert_eq!(d.feed(b"j", ms(50), keys), [after], "{what}");
    });
}

#[test]
fn the_pane_has_every_paste_start_bracket_whole_whatever_the_timeouts() {
    every_run(|keys, reads, vi, what| {
        for waits in 0..1 << reads.len() {
            let (actions, _) = feed_run(keys, reads, vi, waits);
            let mut pane = Vec::new();
            for action in &actions {
                match action {
                    InputAction::Forward(bytes) => pane.extend(bytes),
                    InputAction::Paste { bytes, starts } => {
                        let whole = (0..PASTE_START.len()).any(|had| {
                            pane.ends_with(&PASTE_START[..had])
                                && bytes.starts_with(&PASTE_START[had..])
                        });
                        assert!(
                            !*starts || whole,
                            "{what}, waits {waits:b}: {pane:?} then {bytes:?}"
                        );
                        pane.extend(bytes);
                    }
                    _ => {}
                }
            }
        }
    });
}

#[test]
fn a_key_swallowed_as_a_box_ends_is_given_up_on_under_a_copy_base() {
    let keys = keys();
    let mut d = PrefixDecoder::default();
    d.set_taker(Taker::Box {
        nth: 1,
        kind: BoxKind::Every,
    });
    let read = d.decode_next(b"\x1b[1", t0(), &keys, d.under());
    assert_eq!(read.actions, [], "a key begun while a line box is up");
    assert!(read.done);
    d.set_taker(Taker::Pane);
    d.set_base(VI);
    assert_eq!(d.feed(b";", ms(1), &keys), []);
    let due = d.deadline().expect("the swallowed key is given up on");
    assert_eq!(d.expire(due, &keys), [], "its bytes are swallowed");
    assert_eq!(d.feed(b"j", due, &keys), [key_in("j", VI)]);
}

#[test]
fn a_key_of_a_base_replaced_while_it_was_typed_opens_no_repeat_window() {
    let keys = key_table(
        "C-b",
        "none",
        10,
        &[(Table::CopyModeVi, "Up", "send -X cursor-up", true)],
    );
    let mut d = up_typed_as_copy_mode_ends(&keys);
    assert_eq!(d.feed(b"\x1b[A", ms(2), &keys), [forward(b"\x1b[A")]);
}

#[test]
fn an_introducer_alone_is_a_key_of_the_base_and_may_begin_a_paste() {
    let binding = (Table::CopyModeVi, "M-[", "send -X cursor-up", false);
    let keys = key_table("C-b", "none", 10, &[binding]);
    let mut d = in_vi();
    assert_eq!(d.feed(b"\x1b[", t0(), &keys), []);
    assert_eq!(d.expire(ms(10), &keys), [key_in("M-[", VI)]);
    assert_eq!(
        d.feed(b"200~hi\x1b[201~", ms(20), &keys),
        [pasted(b"\x1b[200~hi\x1b[201~")]
    );
}
