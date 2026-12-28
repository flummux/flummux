//! Keys typed in a key table the client was switched into.

use flummux_config::Table;

use super::paste::{after_an_escape_that_was_a_prefix_key, holding_a_bracket, pasted};
use super::*;
use crate::bindings::TableId;
use crate::keys::paste::{PASTE_IDLE, PASTE_START};
use crate::testing::key_table;

/// The default bindings plus these entries, with an `escape-time` of 10 ms.
fn tabled(extra: &[(Table, &str, &str, bool)]) -> KeyTable {
    key_table("C-b", "none", 10, extra)
}

/// A decoder, and a table `t` that opens a window on `h` and on `2`, with its
/// id.
fn in_t() -> (PrefixDecoder, KeyTable, TableId) {
    let keys = tabled(&[
        (Table::Named("t".into()), "h", "new-window", false),
        (Table::Named("t".into()), "2", "new-window", false),
    ]);
    let t = keys.table_named("t").expect("declared");
    (PrefixDecoder::default(), keys, t)
}

/// A decoder that was switched to `t` of [`in_t`] while it held a `[`, with
/// the keys and the id of `t`.
fn switched_while_holding() -> (PrefixDecoder, KeyTable, TableId) {
    let (_, keys, t) = in_t();
    let (mut d, _) = holding_a_bracket(&keys);
    d.switch_table(t);
    (d, keys, t)
}

#[test]
fn after_switch_table_a_key_is_looked_up_there() {
    let (mut d, keys, t) = in_t();
    d.switch_table(t);
    assert_eq!(d.feed(b"h", t0(), &keys), [key_in("h", t)]);
    assert_eq!(d.feed(b"h", t0(), &keys), [forward(b"h")]);
}

#[test]
fn a_press_tmux_does_not_bind_is_swallowed_in_a_table() {
    let (mut d, keys, t) = in_t();
    let keys = keys.with_mouse(true);
    for report in [&b"\x1b[<66;2;2M"[..], b"\x1b[<128;2;2M"] {
        d.switch_table(t);
        assert_eq!(d.feed(report, t0(), &keys), [], "{report:?}");
        assert_eq!(d.feed(b"h", t0(), &keys), [forward(b"h")]);
    }
}

#[test]
fn switch_table_leaves_a_paste_alone() {
    let (mut d, keys, t) = in_t();
    assert_eq!(
        d.feed(b"\x1b[200~ab", t0(), &keys),
        [pasted(b"\x1b[200~ab")]
    );
    d.switch_table(t);
    assert_eq!(
        d.feed(b"c\x1b[201~h", t0(), &keys),
        [
            InputAction::Paste {
                bytes: b"c\x1b[201~".to_vec(),
                starts: false,
            },
            forward(b"h"),
        ]
    );
}

#[test]
fn switch_table_ends_a_repeat_window() {
    let keys = tabled(&[]);
    let mut d = PrefixDecoder::default();
    assert_eq!(d.feed(b"\x02\x1b[1;5A", t0(), &keys), [key("C-Up")]);
    d.switch_table(TableId::ROOT);
    assert_eq!(d.feed(b"\x1b[1;5A", t0(), &keys), [forward(b"\x1b[1;5A")]);
}

#[test]
fn a_step_ends_after_a_key() {
    let keys = tabled(&[]);
    let mut d = PrefixDecoder::default();
    assert_eq!(
        step(&mut d, b"ab\x02cxy", t0(), &keys),
        (vec![forward(b"ab"), key("c")], 4, false)
    );
    assert_eq!(
        step(&mut d, b"xy", t0(), &keys),
        (vec![forward(b"xy")], 2, true)
    );
}

#[test]
fn a_key_that_was_due_is_a_step_of_its_own_that_uses_no_byte() {
    let keys = tabled(&[]);
    let mut d = PrefixDecoder::default();
    d.feed(b"\x02\x1b", t0(), &keys);
    assert_eq!(
        step(&mut d, b"h", ms(20), &keys),
        (vec![key("Escape")], 0, false)
    );
    assert_eq!(
        step(&mut d, b"h", ms(20), &keys),
        (vec![forward(b"h")], 1, true)
    );
    assert_eq!(step(&mut d, b"", ms(20), &keys), (vec![], 0, true));
}

#[test]
fn holds_paste_sees_a_start_bracket_or_a_paste_in_progress() {
    let keys = tabled(&[]);
    let mut d = PrefixDecoder::default();
    assert!(!d.holds_paste(b"abc"));
    assert!(!d.holds_paste(b"\x1b[20"));
    assert!(d.holds_paste(b"a\x1b[200~b"));
    d.feed(b"\x1b[200~x", t0(), &keys);
    assert!(d.holds_paste(b"abc"));
}

#[test]
fn an_introducer_alone_is_a_key_of_the_table_switched_to() {
    let keys = tabled(&[(Table::Named("t".into()), "M-[", "new-window", false)]);
    let t = keys.table_named("t").expect("declared");
    let mut d = PrefixDecoder::default();
    d.switch_table(t);
    assert_eq!(d.feed(b"\x1b[", ms(0), &keys), []);
    assert_eq!(d.expire(ms(10), &keys), [key_in("M-[", t)]);
}

#[test]
fn a_sequence_cut_off_in_the_table_switched_to_is_swallowed() {
    let (mut d, keys, t) = in_t();
    d.switch_table(t);
    assert_eq!(d.feed(b"\x1b[1", ms(0), &keys), []);
    assert_eq!(d.expire(ms(10), &keys), []);
    assert_eq!(d.feed(b"h", ms(20), &keys), [forward(b"h")]);
}

#[test]
fn a_key_that_breaks_off_a_held_bracket_is_read_in_the_table_switched_to() {
    let (mut d, keys, t) = switched_while_holding();
    assert_eq!(
        d.feed(b"hh", ms(1001), &keys),
        [forward(b"["), key_in("h", t), forward(b"h")]
    );
}

#[test]
fn a_byte_held_since_a_switch_is_read_in_the_table_switched_to() {
    let (mut d, keys, t) = switched_while_holding();
    assert_eq!(d.feed(b"2", ms(1001), &keys), []);
    let due = d.deadline().expect("the held bytes have a deadline");
    assert_eq!(d.expire(due, &keys), [forward(b"["), key_in("2", t)]);
    assert_eq!(d.feed(b"2", due, &keys), [forward(b"2")]);

    let (mut d, keys, t) = switched_while_holding();
    assert_eq!(
        d.feed(b"20h", ms(1001), &keys),
        [forward(b"["), key_in("2", t), forward(b"0h")]
    );
}

#[test]
fn a_held_bracket_that_completes_after_a_switch_is_a_paste_that_ends_the_table() {
    let (mut d, keys, _) = switched_while_holding();
    assert_eq!(
        d.feed(b"200~\x02c\x1b[201~h", ms(1001), &keys),
        [pasted(b"\x1b[200~\x02c\x1b[201~"), forward(b"h")]
    );

    let (mut d, keys, _) = switched_while_holding();
    assert_eq!(d.feed(b"200~", ms(1001), &keys), [pasted(PASTE_START)]);
    let quiet = ms(1001) + PASTE_IDLE;
    assert_eq!(d.feed(b"h", quiet, &keys), [forward(b"h")]);
}

#[test]
fn a_table_waits_for_a_held_bracket_no_longer_than_its_taker() {
    let (_, keys, t) = in_t();
    let mut d = after_an_escape_that_was_a_prefix_key(&keys);
    d.set_taker(Taker::Numbers { nth: 1 });
    assert_eq!(d.feed(b"[", ms(1000), &keys), []);
    d.switch_table(t);
    d.set_taker(Taker::Pane);
    assert_eq!(d.feed(b"h", ms(1001), &keys), [key_in("h", t)]);
}
