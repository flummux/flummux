//! Bracketed pastes: forwarded to the pane whole, never read as keys.

use super::*;
use crate::keys::paste::PASTE_IDLE;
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

/// The bytes `actions` forward, asserting that nothing else came out.
fn forwarded(actions: &[InputAction]) -> Vec<u8> {
    actions
        .iter()
        .flat_map(|action| match action {
            InputAction::Forward(bytes) => bytes.iter().copied(),
            other => panic!("expected only forwarded bytes, got {other:?}"),
        })
        .collect()
}

#[test]
fn a_pasted_prefix_and_key_run_no_binding() {
    for_every_mode(|keys, mode| {
        let mut d = PrefixDecoder::default();
        assert_eq!(d.feed(PASTE, t0(), keys), [forward(PASTE)], "mode {mode}");
        let root_key = b"\x1b[200~\x1c\x1b[201~";
        assert_eq!(
            d.feed(root_key, t0(), keys),
            [forward(root_key)],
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
        assert_eq!(d.feed(paste, t0(), keys), [forward(paste)], "mode {mode}");
    });
}

#[test]
fn a_paste_with_no_end_bracket_ends_after_paste_idle() {
    for_every_mode(|keys, mode| {
        let mut d = PrefixDecoder::default();
        assert_eq!(
            d.feed(b"\x1b[200~ab", ms(0), keys),
            [forward(b"\x1b[200~ab")],
            "mode {mode}"
        );
        assert_eq!(d.deadline(), Some(ms(0) + PASTE_IDLE), "mode {mode}");
        assert_eq!(
            d.feed(b"\x02d", ms(1000), keys),
            [forward(b"\x02d")],
            "mode {mode}"
        );
        assert_eq!(d.deadline(), Some(ms(1000) + PASTE_IDLE), "mode {mode}");
        assert_eq!(d.expire(ms(1000) + PASTE_IDLE, keys), [], "mode {mode}");
        assert_eq!(d.deadline(), None, "mode {mode}");
        let after = ms(1000) + PASTE_IDLE;
        assert_eq!(d.feed(b"\x02d", after, keys), [key("d")], "mode {mode}");

        let mut d = PrefixDecoder::default();
        assert_eq!(
            d.feed(b"\x1b[200~", ms(0), keys),
            [forward(b"\x1b[200~")],
            "mode {mode}"
        );
        let due = ms(0) + PASTE_IDLE;
        assert_eq!(d.feed(b"\x02d", due, keys), [key("d")], "mode {mode}");
    });
}

#[test]
fn a_paste_after_the_prefix_cancels_it() {
    for_every_mode(|keys, mode| {
        let mut d = PrefixDecoder::default();
        assert_eq!(
            d.feed(b"\x02\x1b[200~d\x1b[201~", t0(), keys),
            [forward(b"\x1b[200~d\x1b[201~")],
            "mode {mode}"
        );
        assert_eq!(d.feed(b"d", t0(), keys), [forward(b"d")], "mode {mode}");
    });
}

#[test]
fn a_paste_in_the_repeat_window_reaches_the_pane() {
    let (mut d, keys) = after_repeatable(500);
    assert_eq!(at(&mut d, &keys, 10, PASTE), [forward(PASTE)]);
    assert_eq!(at(&mut d, &keys, 20, b"\x1b[1;5A"), [forward(b"\x1b[1;5A")]);
}

#[test]
fn reset_keeps_a_paste_in_progress() {
    for_every_mode(|keys, mode| {
        let mut d = PrefixDecoder::default();
        assert_eq!(
            d.feed(b"\x1b[200~a", ms(0), keys),
            [forward(b"\x1b[200~a")],
            "mode {mode}"
        );
        assert_eq!(d.reset(), [], "mode {mode}");
        assert_eq!(d.deadline(), Some(ms(0) + PASTE_IDLE), "mode {mode}");
        assert_eq!(
            d.feed(b"\x02d\x1b[201~", ms(1), keys),
            [forward(b"\x02d\x1b[201~")],
            "mode {mode}"
        );

        let mut d = PrefixDecoder::default();
        let mut bytes = forwarded(&d.feed(b"\x1b[20", ms(0), keys));
        bytes.extend(forwarded(&d.reset()));
        bytes.extend(forwarded(&d.feed(b"0~\x02d", ms(1), keys)));
        assert_eq!(bytes, b"\x1b[200~\x02d", "mode {mode}");
    });
}

#[test]
fn a_prefix_byte_that_closes_the_start_bracket_starts_the_paste() {
    let keys = key_table("~", "none", 10, &[]);
    let mut d = PrefixDecoder::default();
    let paste = b"\x1b[200~c\x1b[201~";
    assert_eq!(d.feed(paste, t0(), &keys), [forward(paste)]);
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
fn after_an_escape_that_was_a_prefix_key(keys: &KeyTable) -> PrefixDecoder {
    let mut d = PrefixDecoder::default();
    let mut actions = d.feed(b"\x02\x1b", ms(0), keys);
    actions.extend(d.expire(ms(1000), keys));
    assert_eq!(actions, [key("Escape")]);
    d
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
    let mut d = after_an_escape_that_was_a_prefix_key(&keys);
    assert_eq!(d.feed(b"[", ms(1000), &keys), []);
    let due = d.deadline().expect("the held byte has a deadline");
    assert_eq!(forwarded(&d.expire(due, &keys)), b"[");
    assert_eq!(d.deadline(), None);
    assert_eq!(forwarded(&d.feed(b"a", due, &keys)), b"a");
}
