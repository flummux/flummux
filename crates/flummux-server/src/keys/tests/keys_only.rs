//! The keys-only mode a `choose-tree` tree turns on: every key typed
//! without the prefix is given as a key.

use super::*;

/// A decoder over the default table with keys-only on.
fn keys_only() -> PrefixDecoder {
    let mut d = PrefixDecoder::default();
    d.set_keys_only(true);
    d
}

fn root_key(name: &str) -> InputAction {
    InputAction::Key {
        key: name.parse().expect("a valid key name"),
        table: TableId::ROOT,
    }
}

#[test]
fn keys_only_gives_unbound_root_keys_as_keys() {
    let actions = keys_only().feed(b"j\x1b[B", t0(), &table());
    assert_eq!(actions, [root_key("j"), root_key("Down")]);
}

#[test]
fn keys_only_still_honours_the_prefix() {
    assert_eq!(keys_only().feed(b"\x02d", t0(), &table()), [key("d")]);
}

#[test]
fn keys_only_off_forwards_as_before() {
    let mut d = keys_only();
    d.set_keys_only(false);
    assert_eq!(d.feed(b"j", t0(), &table()), [forward(b"j")]);
}

#[test]
fn keys_only_holds_a_lone_escape_then_gives_it_as_a_key() {
    let mut d = keys_only();
    assert_eq!(d.feed(b"\x1b", t0(), &table()), []);
    assert_eq!(d.expire(ms(10_000), &table()), [root_key("Escape")]);
}

#[test]
fn keys_only_keeps_a_paste_whole() {
    let bytes = b"\x1b[200~jj\x1b[201~";
    let actions = keys_only().feed(bytes, t0(), &table());
    assert_eq!(
        actions,
        [InputAction::Paste {
            bytes: bytes.to_vec(),
            starts: true,
        }]
    );
}

#[test]
fn a_held_arrow_in_one_read_is_two_keys() {
    let actions = keys_only().feed(b"\x1b[B\x1b[B", t0(), &table());
    assert_eq!(actions, [root_key("Down"), root_key("Down")]);
}

#[test]
fn keys_only_gives_a_key_after_a_repeat_as_a_key() {
    let mut d = keys_only();
    let after_repeat = d.feed(b"\x02\x1b[1;5Aj", t0(), &table());
    assert_eq!(after_repeat, [key("C-Up"), root_key("j")]);
}
