//! The erase character of the client's terminal, which is the Backspace key.

use flummux_config::Table;

use super::paste::pasted;
use super::*;

/// A decoder for a terminal whose erase character is `erase`.
fn erasing(erase: u8) -> PrefixDecoder {
    let mut d = PrefixDecoder::default();
    d.set_erase(erase);
    d
}

/// What a decoder for a terminal that erases with `^H` makes of `bytes`.
fn feed_control_h(keys: &KeyTable, bytes: &[u8]) -> Vec<InputAction> {
    erasing(0x08).feed(bytes, t0(), keys)
}

#[test]
fn the_erase_byte_is_backspace() {
    let keys = table();
    for (bytes, expected) in [
        (&b"a\x08b"[..], forward(b"a\x7fb")),
        (b"\x1b\x08", forward(b"\x1b\x7f")),
        (b"\x02\x08", key("BSpace")),
        (b"\x02\x1b\x08", key("M-BSpace")),
    ] {
        let whole = feed_control_h(&keys, bytes);
        assert_eq!(whole, std::slice::from_ref(&expected), "{bytes:?}");

        let mut d = erasing(0x08);
        let mut typed = Vec::new();
        let mut pressed = Vec::new();
        for &byte in bytes {
            for action in d.feed(&[byte], t0(), &keys) {
                match action {
                    InputAction::Forward(bytes) => typed.extend(bytes),
                    other => pressed.push(other),
                }
            }
        }
        match expected {
            InputAction::Forward(bytes) => assert_eq!((typed, pressed), (bytes, vec![])),
            other => assert_eq!((typed, pressed), (vec![], vec![other])),
        }
    }
}

#[test]
fn a_binding_on_backspace_runs_and_one_on_the_byte_does_not() {
    let keys = key_table(
        "C-b",
        "none",
        10,
        &[
            (Table::Root, "BSpace", "new-window", false),
            (Table::Root, "C-h", "new-window", false),
        ],
    );
    assert_eq!(feed_control_h(&keys, b"\x08"), [root_key("BSpace")]);

    let mut d = erasing(0x08);
    d.set_base(TableId::COPY_MODE_VI);
    let expected = key_in("BSpace", TableId::COPY_MODE_VI);
    assert_eq!(d.feed(b"\x08", t0(), &table()), [expected]);

    let (mut d, keys) = after_repeatable(500);
    d.set_erase(0x08);
    assert_eq!(at(&mut d, &keys, 10, b"\x08"), [forward(b"\x7f")]);
}

#[test]
fn a_box_is_given_backspace_for_the_erase_byte() {
    for (kind, expected) in [
        (BoxKind::Unprefixed, root_key("BSpace")),
        (BoxKind::Named, forward(b"\x7f")),
    ] {
        let mut d = erasing(0x08);
        d.set_taker(Taker::Box { nth: 1, kind });
        assert_eq!(d.feed(b"\x08", t0(), &table()), [expected], "{kind:?}");
    }
}

#[test]
fn the_erase_byte_after_two_escapes_is_del() {
    let typed = feed_control_h(&table(), b"\x1b\x1b\x08");
    assert_eq!(typed, [forward(b"\x1b\x1b\x7f")]);
}

#[test]
fn the_prefix_is_compared_after_the_mapping() {
    let control_h = key_table("C-h", "none", 10, &[]);
    assert_eq!(feed_control_h(&control_h, b"\x08q"), [forward(b"\x7fq")]);
    let backspace = key_table("BSpace", "none", 10, &[]);
    assert_eq!(feed_control_h(&backspace, b"\x08q"), [key("q")]);
    assert_eq!(
        feed_control_h(&backspace, b"\x1b\x08q"),
        [forward(b"\x1b"), key("q")]
    );
}

#[test]
fn an_arrow_key_is_no_backspace_prefix_where_escape_erases() {
    let keys = key_table("BSpace", "none", 10, &[]);
    let mut d = erasing(0x1b);
    assert_eq!(d.feed(b"\x1b[A", t0(), &keys), [forward(b"\x1b[A")]);
    assert_eq!(d.feed(b"\x7fq", t0(), &keys), [key("q")]);
}

#[test]
fn only_whole_keys_are_mapped() {
    let keys = table();
    let paste = b"\x1b[200~a\x08\x1b[201~";
    assert_eq!(feed_control_h(&keys, paste), [pasted(paste)]);

    for (erase, alone, expected) in [
        (0x1b, &b"\x1b"[..], &b"\x7f"[..]),
        (b'[', b"\x1b[", b"\x1b\x7f"),
    ] {
        let mut d = erasing(erase);
        assert_eq!(d.feed(b"\x1b[A", t0(), &keys), [forward(b"\x1b[A")]);
        assert_eq!(d.feed(alone, t0(), &keys), []);
        assert_eq!(d.expire(ms(10_000), &keys), [forward(expected)]);
    }
    assert_eq!(erasing(b'x').feed(b"x", t0(), &keys), [forward(b"\x7f")]);
}

#[test]
fn an_erase_byte_that_is_off_or_no_key_changes_nothing() {
    let keys = table();
    for erase in [flummux_pty::ERASE, flummux_pty::DISABLED, 0xe9] {
        let mut d = erasing(erase);
        for typed in [&b"\x08"[..], b"\x00", "é".as_bytes()] {
            assert_eq!(d.feed(typed, t0(), &keys), [forward(typed)], "{erase:#x}");
        }
        assert_eq!(d.feed(b"\x02\x08", t0(), &keys), [key("C-h")], "{erase:#x}");
    }
}

#[test]
fn del_is_backspace_whatever_the_erase_byte_is() {
    let keys = table();
    assert_eq!(feed_control_h(&keys, b"\x7f"), [forward(b"\x7f")]);
    assert_eq!(feed_control_h(&keys, b"\x02\x7f"), [key("BSpace")]);
}

#[test]
fn the_erase_byte_outlives_a_reset_and_a_switch_of_table() {
    let mut d = erasing(0x08);
    d.reset();
    assert_eq!(d.feed(b"\x08", t0(), &table()), [forward(b"\x7f")]);

    let named = Table::Named("t".into());
    let keys = key_table("C-b", "none", 10, &[(named, "BSpace", "new-window", false)]);
    let t = keys.table_named("t").expect("declared");
    d.switch_table(t);
    assert_eq!(d.feed(b"\x08", t0(), &keys), [key_in("BSpace", t)]);
}

#[test]
fn a_later_erase_byte_takes_the_place_of_the_first() {
    let mut d = erasing(0x08);
    d.set_erase(flummux_pty::ERASE);
    assert_eq!(d.feed(b"\x08", t0(), &table()), [forward(b"\x08")]);
}
