//! Keys typed without the prefix, and input decoded only when they exist.

use flummux_config::{BindingSpec, Config, Origin, Table};

use super::*;
use crate::testing::key_table;

/// The default bindings plus these `[root-bindings]` entries.
fn rooted(root: &[(&str, &str)], escape_time_ms: u32) -> KeyTable {
    let extra: Vec<_> = root.iter().map(|&(k, c)| (Table::Root, k, c)).collect();
    key_table("C-b", "none", escape_time_ms, &extra)
}

/// What `reads`, typed in turn at once, come to under these root bindings.
fn typed(root: &[(&str, &str)], reads: &[&[u8]]) -> Vec<InputAction> {
    let keys = rooted(root, 10);
    let mut d = PrefixDecoder::default();
    reads
        .iter()
        .flat_map(|read| d.feed(read, t0(), &keys))
        .collect()
}

fn root_key(name: &str) -> InputAction {
    InputAction::Key {
        key: name.parse().expect("a valid key name"),
        table: Table::Root,
    }
}

#[test]
fn root_binding_fires_without_prefix() {
    let keys = rooted(&[("C-\\", "select-pane -l")], 10);
    let mut d = PrefixDecoder::default();
    assert_eq!(d.feed(b"\x1c", t0(), &keys), [root_key("C-\\")]);
    assert_eq!(
        d.feed(b"a\x1cb", t0(), &keys),
        [forward(b"a"), root_key("C-\\"), forward(b"b")]
    );
}

#[test]
fn unbound_keys_forwarded_verbatim_when_decoding_all() {
    let root = [("C-\\", "select-pane -l")];
    assert_eq!(typed(&root, &[b"abc\x1b[A"]), [forward(b"abc\x1b[A")]);
}

#[test]
fn escape_forwarded_immediately_when_no_binding_starts_with_it() {
    let keys = rooted(&[("C-\\", "select-pane -l")], 10);
    assert!(keys.decodes_all());
    assert!(!keys.escape_starts_binding());
    let mut d = PrefixDecoder::default();
    assert_eq!(d.feed(b"\x1b", t0(), &keys), [forward(b"\x1b")]);
    assert_eq!(d.deadline(), None);
}

#[test]
fn escape_held_when_a_root_binding_starts_with_it() {
    let keys = rooted(&[("M-h", "select-pane -L")], 10);
    assert!(keys.escape_starts_binding());
    let mut d = PrefixDecoder::default();
    assert_eq!(d.feed(b"\x1b", ms(0), &keys), []);
    assert_eq!(d.deadline(), Some(ms(10)));
    assert_eq!(d.expire(ms(10), &keys), [forward(b"\x1b")]);
    assert_eq!(d.feed(b"\x1bh", ms(20), &keys), [root_key("M-h")]);
}

#[test]
fn prefix_still_works_with_root_table() {
    let actions = typed(&[("C-\\", "select-pane -l")], &[b"a\x02%\x1c"]);
    assert_eq!(actions, [forward(b"a"), key("%"), root_key("C-\\")]);
}

#[test]
fn escape_then_text_in_one_read_is_forwarded_verbatim() {
    let keys = rooted(&[("M-h", "select-pane -L")], 10);
    let mut d = PrefixDecoder::default();
    assert_eq!(d.feed(b"\x1b:w\r", t0(), &keys), [forward(b"\x1b:w\r")]);
    assert_eq!(d.deadline(), None);
}

#[test]
fn multibyte_char_through_root_decoding_is_verbatim() {
    let keys = key_table(
        "C-b",
        "none",
        10,
        &[
            (Table::Root, "C-\\", "select-pane -l"),
            (Table::Prefix, "›", "select-pane -l"),
        ],
    );
    let bytes = "é›".as_bytes();
    let mut d = PrefixDecoder::default();
    let mut forwarded = Vec::new();
    for chunk in [&bytes[..1], &bytes[1..3], &bytes[3..]] {
        for action in d.feed(chunk, t0(), &keys) {
            assert!(matches!(action, InputAction::Forward(_)), "{action:?}");
            if let InputAction::Forward(more) = action {
                forwarded.extend(more);
            }
        }
    }
    assert_eq!(forwarded, bytes);
    assert_eq!(d.feed("\x02›".as_bytes(), t0(), &keys), [key("›")]);
}

#[test]
fn same_key_in_both_tables_is_not_a_clash() {
    let keys = rooted(&[("z", "resize-pane -Z")], 10);
    assert!(keys.get(&"z".parse().expect("key")).is_some());
    assert!(keys.root(&"z".parse().expect("key")).is_some());
}

#[test]
fn stray_high_byte_is_not_a_latin1_key() {
    let root = [("©", "resize-pane -Z")];
    assert_eq!(typed(&root, &[b"\xa9"]), [forward(b"\xa9")]);
    assert_eq!(typed(&root, &["©".as_bytes()]), [root_key("©")]);
}

#[test]
fn unfinished_sequence_stays_held_and_then_forwards_whole() {
    let root = [("M-h", "select-pane -L")];
    assert_eq!(typed(&root, &[b"\x1b[1;"]), []);
    assert_eq!(typed(&root, &[b"\x1b[1;", b"9A"]), [forward(b"\x1b[1;9A")]);
}

#[test]
fn root_arrow_binding_fires_and_other_arrows_pass() {
    let actions = typed(&[("C-Up", "resize-pane -Z")], &[b"\x1b[1;5A\x1b[A"]);
    assert_eq!(actions, [root_key("C-Up"), forward(b"\x1b[A")]);
}

#[test]
fn escape_prefix_byte_cuts_a_held_root_key_short() {
    let actions = typed(&[("M-h", "select-pane -L")], &[b"\x1b\x02c"]);
    assert_eq!(actions, [forward(b"\x1b"), key("c")]);
}

#[test]
fn root_key_inside_the_repeat_window_fires() {
    let keys = rooted(&[("C-\\", "select-pane -l")], 10);
    let mut d = PrefixDecoder::default();
    assert_eq!(d.feed(b"\x02\x1b[1;5A", ms(0), &keys), [key("C-Up")]);
    assert_eq!(d.feed(b"\x1c", ms(100), &keys), [root_key("C-\\")]);
    assert_eq!(
        d.feed(b"\x1b[1;5A", ms(200), &keys),
        [forward(b"\x1b[1;5A")]
    );
}

#[test]
fn repeat_on_a_root_binding_opens_no_repeat_window() {
    let mut specs = Config::default().bindings().expect("the defaults flatten");
    specs.push(BindingSpec {
        table: Table::Root,
        key: "C-\\".into(),
        command: Some("select-pane -l".into()),
        repeat: true,
        origin: Origin::RootBinding { key: "C-\\".into() },
    });
    let keys = KeyTable::from_specs("C-b", "none", 500, 10, &specs).expect("valid table");
    let mut d = PrefixDecoder::default();
    assert_eq!(d.feed(b"\x1c", ms(0), &keys), [root_key("C-\\")]);
    assert_eq!(d.feed(b"%", ms(10), &keys), [forward(b"%")]);
}
