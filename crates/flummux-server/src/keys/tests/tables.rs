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

#[test]
fn after_switch_table_a_key_is_looked_up_there() {
    let keys = tabled(&[(Table::Named("t".into()), "h", "new-window", false)]);
    let t = keys.table_named("t").expect("declared");
    let mut d = PrefixDecoder::default();
    d.switch_table(t);
    assert_eq!(d.feed(b"h", t0(), &keys), [key_in("h", t)]);
    assert_eq!(d.feed(b"h", t0(), &keys), [forward(b"h")]);
}

#[test]
fn switch_table_leaves_a_paste_alone() {
    let keys = tabled(&[(Table::Named("t".into()), "h", "new-window", false)]);
    let t = keys.table_named("t").expect("declared");
    let mut d = PrefixDecoder::default();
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
