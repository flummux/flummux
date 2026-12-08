//! Keys typed in a key table the client was switched into.

use flummux_config::Table;

use super::*;
use crate::bindings::TableId;
use crate::testing::key_table;

/// The default bindings plus these entries, with an `escape-time` of 10 ms.
fn tabled(extra: &[(Table, &str, &str, bool)]) -> KeyTable {
    key_table("C-b", "none", 10, extra)
}

/// The key `name`, typed in `table`.
fn key_in(name: &str, table: TableId) -> InputAction {
    InputAction::Key {
        key: name.parse().expect("a valid key name"),
        table,
    }
}

/// A decoder, and a table `t` that opens a window on `h`, with its id.
fn in_t() -> (PrefixDecoder, KeyTable, TableId) {
    let keys = tabled(&[(Table::Named("t".into()), "h", "new-window", false)]);
    let t = keys.table_named("t").expect("declared");
    (PrefixDecoder::default(), keys, t)
}

#[test]
fn after_switch_table_a_key_is_looked_up_there() {
    let (mut d, keys, t) = in_t();
    d.switch_table(t);
    assert_eq!(d.feed(b"h", t0(), &keys), [key_in("h", t)]);
    assert_eq!(d.feed(b"h", t0(), &keys), [forward(b"h")]);
}

#[test]
fn switch_table_leaves_a_paste_alone() {
    let (mut d, keys, t) = in_t();
    assert_eq!(
        d.feed(b"\x1b[200~ab", t0(), &keys),
        [InputAction::Paste {
            bytes: b"\x1b[200~ab".to_vec(),
            starts: true,
        }]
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

/// The default bindings plus `r` entering table `t`, where `h` is bound, and
/// Escape in the prefix table entering `t` too.
fn switching() -> KeyTable {
    tabled(&[
        (Table::Prefix, "r", "switch-client -T t", false),
        (Table::Prefix, "Escape", "switch-client -T t", false),
        (Table::Named("t".into()), "h", "new-window", false),
    ])
}

#[test]
fn feed_until_switch_stops_after_a_switching_key() {
    let keys = switching();
    let mut d = PrefixDecoder::default();
    assert_eq!(
        d.feed_until_switch(b"\x02rh", t0(), &keys),
        (vec![key("r")], 2)
    );
    let mut d = PrefixDecoder::default();
    assert_eq!(d.feed(b"\x02rh", t0(), &keys), [key("r"), forward(b"h")]);
}

#[test]
fn an_expired_switching_escape_stops_before_the_read() {
    let keys = switching();
    let mut d = PrefixDecoder::default();
    assert_eq!(d.feed(b"\x02\x1b", t0(), &keys), []);
    assert_eq!(
        d.feed_until_switch(b"h", ms(20), &keys),
        (vec![key("Escape")], 0)
    );
    assert_eq!(
        d.feed_until_switch(b"h", ms(20), &keys),
        (vec![forward(b"h")], 1)
    );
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
