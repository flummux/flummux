//! Focus reports: decoded while `focus-events` is on or by a decoder that
//! expects them, forwarded as typed otherwise.

use super::*;
use crate::testing::key_table;

fn focus_on() -> KeyTable {
    KeyTable::defaults().with_focus_events(true)
}

fn decode(bytes: &[u8]) -> Vec<InputAction> {
    decode_with(&focus_on(), bytes)
}

#[test]
fn focus_reports_decoded() {
    assert_eq!(decode(b"\x1b[I"), [InputAction::Focus(true)]);
    assert_eq!(decode(b"\x1b[O"), [InputAction::Focus(false)]);
    assert_eq!(
        decode(b"a\x1b[Ib"),
        [forward(b"a"), InputAction::Focus(true), forward(b"b")]
    );
}

#[test]
fn focus_events_off_forwards_bytes_verbatim() {
    let mut decoder = PrefixDecoder::default();
    let keys = KeyTable::defaults();
    assert_eq!(decoder.feed(b"\x1b[I", t0(), &keys), [forward(b"\x1b[I")]);
    assert_eq!(decoder.feed(b"\x1b[O", t0(), &keys), [forward(b"\x1b[O")]);
    let rooted = key_table(
        "C-b",
        "none",
        0,
        &[(Table::Root, "C-x", "next-window", false)],
    );
    assert_eq!(decoder.feed(b"\x1b[I", t0(), &rooted), [forward(b"\x1b[I")]);
}

#[test]
fn a_decoder_that_expects_focus_reads_reports_with_the_option_off() {
    let mut decoder = PrefixDecoder::default();
    decoder.expect_focus();
    let keys = KeyTable::defaults();
    assert_eq!(decoder.feed(b"\x1b[", t0(), &keys), []);
    let gained = [InputAction::Focus(true)];
    assert_eq!(decoder.feed(b"I", t0(), &keys), gained);
    decoder.reset();
    assert_eq!(decoder.feed(b"\x1b[I", t0(), &keys), gained);
}

#[test]
fn focus_on_decodes_every_byte_and_holds_escape() {
    let keys = focus_on();
    assert!(keys.decodes_all());
    let mut decoder = PrefixDecoder::default();
    assert_eq!(decoder.feed(b"\x1b", t0(), &keys), []);
    assert!(decoder.deadline().is_some());
}

#[test]
fn focus_report_split_across_reads_is_one_report() {
    let mut decoder = PrefixDecoder::default();
    let keys = focus_on();
    assert_eq!(decoder.feed(b"\x1b", t0(), &keys), []);
    assert_eq!(
        decoder.feed(b"[O", t0(), &keys),
        [InputAction::Focus(false)]
    );
}

#[test]
fn a_focus_report_after_the_prefix_leaves_it_pending() {
    assert_eq!(decode(b"\x02\x1b[Ic"), [InputAction::Focus(true), key("c")]);
    assert_eq!(
        decode(b"\x02\x1b[Oc"),
        [InputAction::Focus(false), key("c")]
    );
    assert_eq!(
        decode(b"\x02\x1b[I\x1b[Oc"),
        [
            InputAction::Focus(true),
            InputAction::Focus(false),
            key("c")
        ]
    );
    assert_eq!(
        decode(b"\x02\x1b[IYx"),
        [InputAction::Focus(true), key("Y"), forward(b"x")]
    );
}

#[test]
fn an_escape_before_a_focus_report_is_kept() {
    assert_eq!(
        decode(b"\x02\x1b\x1b[Ic"),
        [key("Escape"), InputAction::Focus(true), forward(b"c")]
    );
    assert_eq!(
        decode(b"\x1b\x1b[Ix"),
        [forward(b"\x1b"), InputAction::Focus(true), forward(b"x")]
    );
}

#[test]
fn every_escape_typed_before_a_focus_report_is_kept() {
    let kept = [forward(b"\x1b\x1b"), InputAction::Focus(false)];
    assert_eq!(decode(b"\x1b\x1b\x1b[O"), kept);
    let keys = focus_on();
    let mut decoder = PrefixDecoder::default();
    assert_eq!(decoder.feed(b"\x1b\x1b", t0(), &keys), []);
    assert_eq!(decoder.feed(b"\x1b[O", t0(), &keys), kept);
}

#[test]
fn a_focus_report_keeps_repeat_mode_without_extending_it() {
    let focus = [InputAction::Focus(true)];
    let (mut d, keys) = after_repeatable(500);
    let keys = keys.with_focus_events(true);
    assert_eq!(at(&mut d, &keys, 100, b"\x1b[I"), focus);
    assert_eq!(at(&mut d, &keys, 200, C_UP), [key("C-Up")]);

    let (mut d, keys) = after_repeatable(500);
    let keys = keys.with_focus_events(true);
    assert_eq!(at(&mut d, &keys, 400, b"\x1b[I"), focus);
    assert_eq!(at(&mut d, &keys, 501, C_UP), [forward(C_UP)]);
}
