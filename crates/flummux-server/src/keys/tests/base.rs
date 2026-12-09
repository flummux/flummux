//! Keys decoded while the client's base table is one of copy mode's, which
//! takes the place of the root table.

use super::paste::pasted;
use super::*;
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
    assert_eq!(
        in_vi().feed(paste, t0(), &keys()),
        [InputAction::Paste {
            bytes: paste.to_vec(),
            starts: true,
        }]
    );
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

    let mut d = in_vi();
    assert_eq!(d.feed(b"\x1b[", t0(), &keys), []);
    d.set_base(TableId::ROOT);
    assert_eq!(d.feed(b"A", ms(1), &keys), [key_in("Up", VI)]);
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
/// became `copy-mode-vi`.
fn escape_forwarded_then_vi() -> (KeyTable, PrefixDecoder) {
    let keys = with_vi_bracket();
    let mut d = PrefixDecoder::default();
    assert_eq!(d.feed(b"\x1b", t0(), &keys), [forward(b"\x1b")]);
    d.set_base(VI);
    (keys, d)
}

#[test]
fn the_rest_of_a_start_bracket_begun_under_the_root_is_read_as_keys_of_a_copy_base() {
    let (keys, mut d) = escape_forwarded_then_vi();
    assert_eq!(
        d.feed(b"[j", ms(1), &keys),
        [key_in("[", VI), key_in("j", VI)]
    );

    let (keys, mut d) = escape_forwarded_then_vi();
    assert_eq!(d.feed(b"[", ms(1), &keys), [], "held until it is known");
    assert_eq!(d.expire(ms(20), &keys), [key_in("[", VI)]);
}

/// [`escape_forwarded_then_vi`], with the bracket's `[` held and then read
/// as a key of `copy-mode-vi` when its `escape-time` ran out.
fn bracket_keyed_on_timeout() -> (KeyTable, PrefixDecoder) {
    let (keys, mut d) = escape_forwarded_then_vi();
    assert_eq!(d.feed(b"[", ms(1), &keys), []);
    assert_eq!(d.expire(ms(20), &keys), [key_in("[", VI)]);
    (keys, d)
}

#[test]
fn a_start_bracket_read_as_keys_on_a_timeout_still_gives_the_pane_what_it_lacks() {
    let (keys, mut d) = bracket_keyed_on_timeout();
    assert_eq!(
        d.feed(b"200~hi\x1b[201~", ms(21), &keys),
        [pasted(b"[200~hi\x1b[201~")]
    );
}

#[test]
fn a_start_bracket_withheld_once_stays_withheld_after_the_base_returns_to_the_root() {
    let (keys, mut d) = bracket_keyed_on_timeout();
    d.set_base(TableId::ROOT);
    assert_eq!(d.feed(b"20", ms(21), &keys), [], "held until it is known");
    assert_eq!(
        d.feed(b"0~hi\x1b[201~", ms(22), &keys),
        [pasted(b"[200~hi\x1b[201~")]
    );
}

#[test]
fn a_start_bracket_byte_read_as_a_key_is_not_read_again_when_the_bracket_breaks() {
    let (keys, mut d) = bracket_keyed_on_timeout();
    assert_eq!(
        d.feed(b"2j", ms(21), &keys),
        [key_in("j", VI)],
        "the unbound `2` is dropped and `[` is not read twice"
    );
}

#[test]
fn a_start_bracket_begun_under_the_root_still_pastes_in_a_copy_base() {
    let (keys, mut d) = escape_forwarded_then_vi();
    let rest = b"[200~hi\x1b[201~";
    assert_eq!(
        d.feed(rest, ms(1), &keys),
        [InputAction::Paste {
            bytes: rest.to_vec(),
            starts: true,
        }]
    );
}
