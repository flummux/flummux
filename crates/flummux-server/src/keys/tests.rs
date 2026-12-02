use flummux_config::Config;

use super::*;
use crate::bindings::KeyTable;

fn table() -> KeyTable {
    KeyTable::defaults()
}

fn feed(bytes: &[u8]) -> Vec<InputAction> {
    PrefixDecoder::default().feed(bytes, &table())
}

fn forward(bytes: &[u8]) -> InputAction {
    InputAction::Forward(bytes.to_vec())
}

fn key(name: &str) -> InputAction {
    InputAction::Key(name.parse().expect("a valid key name"))
}

#[test]
fn plain_bytes_forward() {
    assert_eq!(feed(b"ls\r"), [forward(b"ls\r")]);
}

#[test]
fn double_prefix_is_a_key() {
    assert_eq!(feed(b"\x02\x02"), [key("C-b")]);
    assert_eq!(
        feed(b"a\x02\x02b"),
        [forward(b"a"), key("C-b"), forward(b"b")]
    );
}

#[test]
fn the_prefixes_come_from_the_table() {
    let specs = Config::default().bindings().expect("the defaults flatten");
    let keys = KeyTable::from_specs("C-a", "`", 500, &specs).expect("valid prefixes");
    let mut decoder = PrefixDecoder::default();
    assert_eq!(decoder.feed(b"\x02", &keys), [forward(b"\x02")]);
    assert_eq!(decoder.feed(b"\x01c", &keys), [key("c")]);
    assert_eq!(decoder.feed(b"`c", &keys), [key("c")]);
    assert_eq!(decoder.feed(b"\x01`", &keys), [key("`")]);
    assert_eq!(decoder.feed(b"`\x01", &keys), [key("C-a")]);
}

#[test]
fn prefix_then_char_is_a_key() {
    assert_eq!(feed(b"a\x02%b"), [forward(b"a"), key("%"), forward(b"b")]);
}

#[test]
fn prefix_split_across_reads() {
    let mut keys = PrefixDecoder::default();
    assert_eq!(keys.feed(b"\x02", &table()), []);
    assert_eq!(keys.feed(b"d", &table()), [key("d")]);
}

#[test]
fn prefix_arrow_forms() {
    let cases: [(&[u8], &str); 5] = [
        (b"\x02\x1b[A", "Up"),
        (b"\x02\x1bOB", "Down"),
        (b"\x02\x1b[1;5C", "C-Right"),
        (b"\x02\x1b[1;3D", "M-Left"),
        (b"\x02\x1b[1B", "Down"),
    ];
    for (bytes, expected) in cases {
        assert_eq!(feed(bytes), [key(expected)], "{bytes:?}");
    }
}

/// `input` is the one key `expected`, whole or fed a byte at a time.
fn assert_decodes(input: &[u8], expected: &str) {
    assert_eq!(feed(input), [key(expected)], "{input:?}");
    let mut keys = PrefixDecoder::default();
    let one_at_a_time: Vec<_> = input
        .iter()
        .flat_map(|&b| keys.feed(&[b], &table()))
        .collect();
    assert_eq!(one_at_a_time, [key(expected)], "{input:?} byte by byte");
}

#[test]
fn named_keys_decode() {
    let cases: [(&[u8], &str); 14] = [
        (b"\x1b[1;5A", "C-Up"),
        (b"\x1b[1;2D", "S-Left"),
        (b"\x1b[5~", "PPage"),
        (b"\x1b[6~", "NPage"),
        (b"\x1b[2~", "IC"),
        (b"\x1b[3~", "DC"),
        (b"\x1b[15;3~", "M-F5"),
        (b"\x1b[24~", "F12"),
        (b"\x1bOP", "F1"),
        (b"\x1b[H", "Home"),
        (b"\x1b[4~", "End"),
        (b"\x1b[Z", "BTab"),
        (b"\x1b[1;8A", "C-M-S-Up"),
        (b"\x1b[1;4P", "M-S-F1"),
    ];
    for (bytes, expected) in cases {
        let mut input = b"\x02".to_vec();
        input.extend_from_slice(bytes);
        assert_decodes(&input, expected);
    }
}

#[test]
fn meta_characters_decode() {
    let cases: [(&[u8], &str); 5] = [
        (b"x", "M-x"),
        ("é".as_bytes(), "M-é"),
        (b"\r", "M-Enter"),
        (b"\x7f", "M-BSpace"),
        ("😀".as_bytes(), "M-😀"),
    ];
    for (bytes, expected) in cases {
        let mut input = b"\x02\x1b".to_vec();
        input.extend_from_slice(bytes);
        assert_decodes(&input, expected);
    }
}

#[test]
fn single_bytes_after_the_prefix_are_named_keys() {
    assert_eq!(feed(b"\x02\r"), [key("Enter")]);
    assert_eq!(feed(b"\x02\t"), [key("Tab")]);
    assert_eq!(feed(b"\x02\x7f"), [key("BSpace")]);
    assert_eq!(feed(b"\x02\0"), [key("C-Space")]);
    assert_eq!(feed(b"\x02\x01"), [key("C-a")]);
    assert_eq!(feed(b"\x02 "), [key("Space")]);
}

#[test]
fn sequence_split_across_reads() {
    let mut keys = PrefixDecoder::default();
    let bytes = b"\x02\x1b[1;5A";
    for &byte in &bytes[..6] {
        assert_eq!(keys.feed(&[byte], &table()), []);
    }
    assert_eq!(keys.feed(&bytes[6..], &table()), [key("C-Up")]);
    assert_eq!(keys.feed(b"z", &table()), [forward(b"z")]);
}

#[test]
fn unknown_sequence_after_prefix_is_swallowed_whole() {
    assert_eq!(feed(b"\x02\x1b[99~x"), [forward(b"x")]);
    assert_eq!(feed(b"\x02\x1b[1;9Ax"), [forward(b"x")]);
    assert_eq!(feed(b"\x02\x1b[1;0Ax"), [forward(b"x")]);
    assert_eq!(feed(b"\x02\x1b[1;2;3Ax"), [forward(b"x")]);
    assert_eq!(feed(b"\x02\x1b[5Ax"), [forward(b"x")]);
    assert_eq!(feed(b"\x02\x1b[Ex"), [forward(b"x")]);
    assert_eq!(feed(b"\x02\x1b[?25hx"), [forward(b"x")]);
    assert_eq!(feed(b"\x02\x1bOzx"), [forward(b"x")]);
}

#[test]
fn overlong_csi_is_abandoned() {
    let mut bytes = b"\x02\x1b[".to_vec();
    bytes.extend([b'1'; 17]);
    bytes.push(b'A');
    let mut keys = PrefixDecoder::default();
    assert_eq!(keys.feed(&bytes, &table()), [forward(b"1A")]);
    assert_eq!(keys.feed(b"z", &table()), [forward(b"z")]);
}

#[test]
fn multibyte_char_after_prefix_is_one_key() {
    assert_eq!(feed("\x02é".as_bytes()), [key("é")]);
    let mut keys = PrefixDecoder::default();
    assert_eq!(keys.feed(b"\x02\xc3", &table()), []);
    assert_eq!(keys.feed(b"\xa9", &table()), [key("é")]);
    assert_eq!(feed("\x02€x".as_bytes()), [key("€"), forward(b"x")]);
}

#[test]
fn broken_utf8_after_prefix_never_reaches_the_pane() {
    assert_eq!(feed(b"\x02\xc3x"), [forward(b"x")]);
    // The interrupting byte is ordinary input, so a prefix still counts.
    assert_eq!(feed(b"\x02\xe2\x82\x02d"), [key("d")]);
    assert_eq!(feed(b"\x02\xe0\x80\x80x"), [forward(b"x")]);
}

#[test]
fn four_byte_char_split_across_three_reads_is_one_key() {
    let mut keys = PrefixDecoder::default();
    assert_eq!(keys.feed(b"\x02\xf0\x9f", &table()), []);
    assert_eq!(keys.feed(b"\x98", &table()), []);
    assert_eq!(keys.feed(b"\x80", &table()), [key("😀")]);
    assert_eq!(keys.feed(b"z", &table()), [forward(b"z")]);
}

#[test]
fn escape_prefixed_arrow_after_prefix_is_a_meta_arrow() {
    let meta_up = key("M-Up");
    assert_eq!(feed(b"\x02\x1b\x1b[A"), std::slice::from_ref(&meta_up));
    assert_eq!(feed(b"\x02\x1b\x1bOA"), std::slice::from_ref(&meta_up));
    assert_eq!(feed(b"\x02\x1b\x1b[Ax"), [meta_up.clone(), forward(b"x")]);
    let mut keys = PrefixDecoder::default();
    for &byte in b"\x02\x1b\x1b[" {
        assert_eq!(keys.feed(&[byte], &table()), []);
    }
    assert_eq!(keys.feed(b"A", &table()), [meta_up]);
    assert_eq!(feed(b"\x02\x1b\x1b[1;5Ax"), [key("C-M-Up"), forward(b"x")]);
}

#[test]
fn prefix_after_escape_starts_a_new_key() {
    assert_eq!(feed(b"\x02\x1b\x02d"), [key("d")]);
    assert_eq!(feed(b"\x02\x1b\x02\x02"), [key("C-b")]);
}

#[test]
fn byte_after_two_escapes_is_swallowed() {
    assert_eq!(feed(b"\x02\x1b\x1bxy"), [forward(b"y")]);
}

#[test]
fn control_byte_aborts_a_sequence_after_prefix() {
    assert_eq!(feed(b"\x02\x1b[\x03"), [forward(b"\x03")]);
    assert_eq!(feed(b"\x02\x1b[1;\x02d"), [key("d")]);
}

#[test]
fn multibyte_char_after_two_escapes_is_swallowed_whole() {
    assert_eq!(feed(b"\x02\x1b\x1b\xc3\xa9x"), [forward(b"x")]);
    assert_eq!(feed(b"\x02\x1b\x1b\xf0\x9f\x98\x80x"), [forward(b"x")]);
    assert_eq!(feed(b"\x02\x1b\x1b\xe2\x02d"), [key("d")]);
}

#[test]
fn broken_utf8_after_escape_is_not_a_key() {
    assert_eq!(feed(b"\x02\x1b\xe2\x02d"), [key("d")]);
    assert_eq!(feed(b"\x02\x1b\xc3x"), [forward(b"x")]);
}

#[test]
fn control_byte_aborts_an_ss3_sequence_after_prefix() {
    assert_eq!(feed(b"\x02\x1bO\x02d"), [key("d")]);
    assert_eq!(feed(b"\x02\x1bO\x03"), [forward(b"\x03")]);
}

#[test]
fn escape_sequences_without_prefix_are_forwarded() {
    assert_eq!(feed(b"\x1b[A"), [forward(b"\x1b[A")]);
}
