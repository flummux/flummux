//! Focus reports: decoded while `focus-events` is on, forwarded as typed
//! otherwise.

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
