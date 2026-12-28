//! Bracketed pastes: marked as pasted and given to the pane whole, never
//! read as keys.

use std::time::Instant;

use super::*;
use crate::keys::paste::{PASTE_IDLE, PASTE_START};
use crate::testing::key_table;

/// A paste holding the prefix and a key it binds.
const PASTE: &[u8] = b"\x1b[200~\x02d\x1b[201~";

/// The default table, and the same with each way of decoding every byte on.
fn every_mode() -> Vec<KeyTable> {
    vec![
        KeyTable::defaults(),
        KeyTable::defaults().with_mouse(true),
        KeyTable::defaults().with_focus_events(true),
        key_table(
            "C-b",
            "none",
            10,
            &[(Table::Root, "C-\\", "select-pane -l", false)],
        ),
    ]
}

/// Runs `check` under each table of [`every_mode`], with the table's index
/// for assertion messages.
fn for_every_mode(check: impl Fn(&KeyTable, usize)) {
    for (mode, keys) in every_mode().iter().enumerate() {
        check(keys, mode);
    }
}

/// The bytes `actions` give the pane, typed or pasted, asserting that
/// nothing else came out.
fn forwarded(actions: &[InputAction]) -> Vec<u8> {
    actions
        .iter()
        .flat_map(|action| match action {
            InputAction::Forward(bytes) | InputAction::Paste { bytes, .. } => bytes.iter().copied(),
            other => panic!("expected only bytes for the pane, got {other:?}"),
        })
        .collect()
}

/// Bytes of a paste that hold its start bracket.
pub(super) fn pasted(bytes: &[u8]) -> InputAction {
    InputAction::Paste {
        bytes: bytes.to_vec(),
        starts: true,
    }
}

/// Bytes of a paste that began in an earlier read.
fn more_pasted(bytes: &[u8]) -> InputAction {
    InputAction::Paste {
        bytes: bytes.to_vec(),
        starts: false,
    }
}

/// Under each table of [`every_mode`], feeds one fresh decoder `reads` in
/// order, each at its time, asserting that each decodes to the actions given
/// with it.
fn assert_reads(reads: &[(&[u8], Instant, Vec<InputAction>)]) {
    for_every_mode(|keys, mode| {
        let mut d = PrefixDecoder::default();
        for (bytes, at, actions) in reads {
            let decoded = d.feed(bytes, *at, keys);
            assert_eq!(&decoded, actions, "mode {mode}, read {bytes:?}");
        }
    });
}

#[test]
fn a_paste_is_marked_from_its_start_bracket_to_its_end() {
    let marked = vec![
        forward(b"ab"),
        pasted(b"\x1b[200~xy\x1b[201~"),
        forward(b"cd"),
    ];
    assert_reads(&[(b"ab\x1b[200~xy\x1b[201~cd", t0(), marked)]);
}

#[test]
fn a_key_cut_short_by_a_paste_is_typed_ahead_of_it() {
    let typed_first = vec![forward(b"\x1b"), pasted(b"\x1b[200~x")];
    assert_reads(&[(b"\x1b\x1b[200~x", t0(), typed_first)]);
}

#[test]
fn a_paste_split_over_reads_is_marked_in_every_read() {
    assert_reads(&[
        (b"\x1b[200~x", t0(), vec![pasted(b"\x1b[200~x")]),
        (b"y", t0(), vec![more_pasted(b"y")]),
        (b"\x1b[201~", t0(), vec![more_pasted(b"\x1b[201~")]),
        (b"y", t0(), vec![forward(b"y")]),
    ]);
}

#[test]
fn a_paste_without_its_end_is_over_after_paste_idle() {
    let after = ms(0) + PASTE_IDLE;
    assert_reads(&[
        (b"\x1b[200~", ms(0), vec![pasted(b"\x1b[200~")]),
        (b"y", after, vec![forward(b"y")]),
        (b"\x02d", after, vec![key("d")]),
    ]);
}

#[test]
fn a_pasted_prefix_and_key_run_no_binding() {
    for_every_mode(|keys, mode| {
        let mut d = PrefixDecoder::default();
        assert_eq!(d.feed(PASTE, t0(), keys), [pasted(PASTE)], "mode {mode}");
        let root_key = b"\x1b[200~\x1c\x1b[201~";
        assert_eq!(
            d.feed(root_key, t0(), keys),
            [pasted(root_key)],
            "mode {mode}"
        );
        assert_eq!(d.feed(b"\x02d", t0(), keys), [key("d")], "mode {mode}");
    });
}

#[test]
fn a_paste_split_across_reads_is_one_paste() {
    let reads: [&[u8]; 4] = [b"\x1b[20", b"0~a\x02", b"d\x1b[2", b"01~"];
    for_every_mode(|keys, mode| {
        let mut d = PrefixDecoder::default();
        let actions: Vec<_> = reads
            .iter()
            .flat_map(|read| d.feed(read, t0(), keys))
            .collect();
        assert_eq!(forwarded(&actions), reads.concat(), "mode {mode}");
        assert_eq!(d.feed(b"\x02d", t0(), keys), [key("d")], "mode {mode}");
    });
}

#[test]
fn a_start_bracket_split_by_escape_time_still_starts_the_paste() {
    for_every_mode(|keys, mode| {
        for split in [&b"\x1b"[..], b"\x1b[", b"\x1b[20"] {
            let rest = &PASTE[split.len()..];
            let mut d = PrefixDecoder::default();
            let mut actions = d.feed(split, ms(0), keys);
            actions.extend(d.expire(ms(100), keys));
            actions.extend(d.feed(rest, ms(100), keys));
            assert_eq!(forwarded(&actions), PASTE, "mode {mode}, split {split:?}");
            assert_eq!(
                d.feed(b"\x02d", ms(100), keys),
                [key("d")],
                "mode {mode}, split {split:?}"
            );
        }
    });
}

#[test]
fn pasted_reports_reach_the_pane_as_typed() {
    let paste = b"\x1b[200~\x1b[<0;10;5M\x1b[I\x1b[O\x02\x1b[201~";
    for_every_mode(|keys, mode| {
        let mut d = PrefixDecoder::default();
        assert_eq!(d.feed(paste, t0(), keys), [pasted(paste)], "mode {mode}");
    });
}

#[test]
fn a_paste_with_no_end_bracket_ends_after_paste_idle() {
    for_every_mode(|keys, mode| {
        let mut d = PrefixDecoder::default();
        assert_eq!(
            d.feed(b"\x1b[200~ab", ms(0), keys),
            [pasted(b"\x1b[200~ab")],
            "mode {mode}"
        );
        assert_eq!(d.deadline(), Some(ms(0) + PASTE_IDLE), "mode {mode}");
        assert_eq!(
            d.feed(b"\x02d", ms(1000), keys),
            [more_pasted(b"\x02d")],
            "mode {mode}"
        );
        assert_eq!(d.deadline(), Some(ms(1000) + PASTE_IDLE), "mode {mode}");
        assert_eq!(d.expire(ms(1000) + PASTE_IDLE, keys), [], "mode {mode}");
        assert_eq!(d.deadline(), None, "mode {mode}");
        let after = ms(1000) + PASTE_IDLE;
        assert_eq!(d.feed(b"\x02d", after, keys), [key("d")], "mode {mode}");
    });
}

#[test]
fn a_paste_after_the_prefix_cancels_it() {
    for_every_mode(|keys, mode| {
        let mut d = PrefixDecoder::default();
        assert_eq!(
            d.feed(b"\x02\x1b[200~d\x1b[201~", t0(), keys),
            [pasted(b"\x1b[200~d\x1b[201~")],
            "mode {mode}"
        );
        assert_eq!(d.feed(b"d", t0(), keys), [forward(b"d")], "mode {mode}");
    });
}

#[test]
fn a_paste_in_the_repeat_window_reaches_the_pane() {
    let (mut d, keys) = after_repeatable(500);
    assert_eq!(at(&mut d, &keys, 10, PASTE), [pasted(PASTE)]);
    assert_eq!(at(&mut d, &keys, 20, b"\x1b[1;5A"), [forward(b"\x1b[1;5A")]);
}

/// Under each mode, a paste begun while `taker` took the keys, before
/// `forget` runs on the decoder, giving nothing to the pane, goes on after it
/// to its end bracket, and keys are decoded again after that.
fn assert_a_paste_outlasts(taker: Taker, forget: impl Fn(&mut PrefixDecoder) -> Vec<InputAction>) {
    for_every_mode(|keys, mode| {
        let mut d = PrefixDecoder::default();
        d.set_taker(taker);
        assert_eq!(
            d.feed(b"\x1b[200~a", ms(0), keys),
            [pasted(b"\x1b[200~a")],
            "mode {mode}"
        );
        assert_eq!(forget(&mut d), [], "mode {mode}");
        assert_eq!(d.deadline(), Some(ms(0) + PASTE_IDLE), "mode {mode}");
        assert_eq!(
            d.feed(b"\x02d\x1b[201~", ms(1), keys),
            [more_pasted(b"\x02d\x1b[201~")],
            "mode {mode}"
        );
        assert_eq!(d.feed(b"x", ms(1), keys), [forward(b"x")], "mode {mode}");
    });
}

#[test]
fn reset_keeps_a_paste_in_progress() {
    assert_a_paste_outlasts(Taker::Pane, PrefixDecoder::reset);
    for_every_mode(|keys, mode| {
        let mut d = PrefixDecoder::default();
        let mut bytes = forwarded(&d.feed(b"\x1b[20", ms(0), keys));
        bytes.extend(forwarded(&d.reset()));
        bytes.extend(forwarded(&d.feed(b"0~\x02d", ms(1), keys)));
        assert_eq!(bytes, b"\x1b[200~\x02d", "mode {mode}");
    });
}

#[test]
fn a_taker_that_goes_keeps_a_paste_begun_under_it_in_progress() {
    let prompt = Taker::Box {
        nth: 1,
        kind: BoxKind::Every,
    };
    assert_a_paste_outlasts(prompt, |d| {
        d.set_taker(Taker::Pane);
        Vec::new()
    });
}

#[test]
fn a_prefix_byte_that_closes_the_start_bracket_starts_the_paste() {
    let keys = key_table("~", "none", 10, &[]);
    let mut d = PrefixDecoder::default();
    let paste = b"\x1b[200~c\x1b[201~";
    assert_eq!(d.feed(paste, t0(), &keys), [pasted(paste)]);
    assert_eq!(d.feed(b"~c", t0(), &keys), [key("c")]);
}

#[test]
fn reset_after_the_prefix_keeps_a_start_bracket_held_part_way() {
    for_every_mode(|keys, mode| {
        let mut d = PrefixDecoder::default();
        let mut bytes = forwarded(&d.feed(b"\x02\x1b[20", ms(0), keys));
        bytes.extend(forwarded(&d.reset()));
        bytes.extend(forwarded(&d.feed(b"0~\x02d\x1b[201~", ms(1), keys)));
        assert_eq!(bytes, b"\x1b[200~\x02d\x1b[201~", "mode {mode}");
        assert_eq!(d.feed(b"\x02d", ms(1), keys), [key("d")], "mode {mode}");

        let mut d = PrefixDecoder::default();
        let mut bytes = forwarded(&d.feed(b"\x02\x1b[2", ms(0), keys));
        bytes.extend(forwarded(&d.reset()));
        bytes.extend(forwarded(&d.feed(b"~", ms(1), keys)));
        assert_eq!(bytes, b"~", "mode {mode}");
    });
}

/// A decoder that was fed the prefix and an Escape, which `escape-time`
/// then ended as the key after the prefix, at `ms(1000)`.
pub(super) fn after_an_escape_that_was_a_prefix_key(keys: &KeyTable) -> PrefixDecoder {
    let mut d = PrefixDecoder::default();
    let mut actions = d.feed(b"\x02\x1b", ms(0), keys);
    actions.extend(d.expire(ms(1000), keys));
    assert_eq!(actions, [key("Escape")]);
    d
}

/// [`after_an_escape_that_was_a_prefix_key`], then a `[` at `ms(1000)`, which
/// is held, with the time it is held until.
pub(super) fn holding_a_bracket(keys: &KeyTable) -> (PrefixDecoder, Instant) {
    let mut d = after_an_escape_that_was_a_prefix_key(keys);
    assert_eq!(d.feed(b"[", ms(1000), keys), []);
    let due = d.deadline().expect("the held byte has a deadline");
    (d, due)
}

#[test]
fn a_start_bracket_whose_escape_ended_as_a_prefix_key_reaches_the_pane_whole() {
    let keys = KeyTable::defaults();
    let mut d = after_an_escape_that_was_a_prefix_key(&keys);
    let paste = b"\x1b[200~text\x1b[201~";
    let actions = d.feed(&paste[1..], ms(1000), &keys);
    assert_eq!(forwarded(&actions), paste);
}

#[test]
fn a_bracket_broken_off_after_its_escape_was_a_key_is_typed_text() {
    let keys = KeyTable::defaults();
    for typed in [&b"[x"[..], b"[2x", b"[200x", b"x"] {
        let mut d = after_an_escape_that_was_a_prefix_key(&keys);
        let actions = d.feed(typed, ms(1000), &keys);
        assert_eq!(forwarded(&actions), typed, "{typed:?}");
    }
}

#[test]
fn the_held_rest_of_a_start_bracket_is_typed_text_after_escape_time() {
    let keys = KeyTable::defaults();
    let (mut d, due) = holding_a_bracket(&keys);
    assert_eq!(forwarded(&d.expire(due, &keys)), b"[");
    assert_eq!(d.deadline(), None);
    assert_eq!(forwarded(&d.feed(b"a", due, &keys)), b"a");
}

#[test]
fn a_reset_keeps_the_deadline_of_the_held_rest_of_a_start_bracket() {
    let keys = KeyTable::defaults();
    let (mut d, due) = holding_a_bracket(&keys);
    assert_eq!(d.reset(), []);
    assert_eq!(d.deadline(), Some(due));
    assert_eq!(d.expire(due, &keys), [forward(b"[")]);
    assert_eq!(d.deadline(), None);
}

#[test]
fn a_held_start_bracket_that_completes_after_a_reset_reaches_the_pane_whole() {
    let keys = KeyTable::defaults();
    let (mut d, _) = holding_a_bracket(&keys);
    assert_eq!(d.reset(), []);
    assert_eq!(
        d.feed(b"200~\x02c", ms(1001), &keys),
        [pasted(b"\x1b[200~\x02c")]
    );
}

#[test]
fn a_start_bracket_given_up_on_after_the_prefix_still_reaches_the_pane_whole() {
    for_every_mode(|keys, mode| {
        for split in 2..PASTE_START.len() {
            let mut d = PrefixDecoder::default();
            let first = [b"\x02", &PASTE[..split]].concat();
            assert_eq!(
                d.feed(&first, ms(0), keys),
                [],
                "mode {mode}, split {split}"
            );
            let given_up_on = d.expire(ms(10), keys);
            if split == 2 {
                assert_eq!(given_up_on, [key("M-[")], "mode {mode}");
            } else {
                assert_eq!(given_up_on, [], "mode {mode}, split {split}");
            }
            assert_eq!(
                d.feed(&PASTE[split..], ms(20), keys),
                [pasted(PASTE)],
                "mode {mode}, split {split}"
            );
        }
    });
}

#[test]
fn a_step_never_splits_a_paste_or_parts_it_from_the_typing_before_it() {
    let keys = table();
    let mut d = PrefixDecoder::default();
    let read = b"ab\x1b[200~x\x02cy\x1b[201~cd";
    let paste = pasted(b"\x1b[200~x\x02cy\x1b[201~");
    assert_eq!(
        step(&mut d, read, t0(), &keys),
        (vec![forward(b"ab"), paste], read.len() - 2, false)
    );
}

#[test]
fn a_start_bracket_whose_introducer_fired_is_a_paste_or_typed_text() {
    let keys = key_table(
        "C-b",
        "none",
        10,
        &[(Table::Root, "M-[", "select-pane -l", false)],
    );
    let mut d = PrefixDecoder::default();
    assert_eq!(d.feed(b"\x1b[", ms(0), &keys), []);
    assert_eq!(d.expire(ms(10), &keys), [root_key("M-[")]);
    assert_eq!(d.feed(&PASTE[2..], ms(20), &keys), [pasted(PASTE)]);

    assert_eq!(d.feed(b"\x1b[", ms(30), &keys), []);
    assert_eq!(d.expire(ms(40), &keys), [root_key("M-[")]);
    assert_eq!(d.feed(b"2", ms(50), &keys), []);
    assert_eq!(d.expire(ms(60), &keys), [forward(b"2")]);
}
