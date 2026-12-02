use super::*;
use crate::command::Direction;

fn feed(bytes: &[u8]) -> Vec<InputAction> {
    PrefixDecoder::default().feed(bytes)
}

fn forward(bytes: &[u8]) -> InputAction {
    InputAction::Forward(bytes.to_vec())
}

fn key(k: Key) -> InputAction {
    InputAction::Key(k)
}

#[test]
fn plain_bytes_forward() {
    assert_eq!(feed(b"ls\r"), [forward(b"ls\r")]);
}

#[test]
fn double_prefix_sends_literal() {
    assert_eq!(feed(b"\x02\x02"), [forward(b"\x02")]);
    // A literal prefix joins the bytes around it rather than splitting them.
    assert_eq!(feed(b"a\x02\x02b"), [forward(b"a\x02b")]);
}

#[test]
fn prefix_then_char_is_a_key() {
    assert_eq!(
        feed(b"a\x02%b"),
        [forward(b"a"), key(Key::Char('%')), forward(b"b")]
    );
}

#[test]
fn prefix_split_across_reads() {
    let mut keys = PrefixDecoder::default();
    assert_eq!(keys.feed(b"\x02"), []);
    assert_eq!(keys.feed(b"d"), [key(Key::Char('d'))]);
}

#[test]
fn prefix_arrow_forms() {
    let cases: [(&[u8], Key); 4] = [
        (b"\x02\x1b[A", Key::Arrow(Direction::Up, Modifier::None)),
        (b"\x02\x1bOB", Key::Arrow(Direction::Down, Modifier::None)),
        (
            b"\x02\x1b[1;5C",
            Key::Arrow(Direction::Right, Modifier::Ctrl),
        ),
        (
            b"\x02\x1b[1;3D",
            Key::Arrow(Direction::Left, Modifier::Meta),
        ),
    ];
    for (bytes, expected) in cases {
        assert_eq!(feed(bytes), [key(expected)], "{bytes:?}");
    }
    assert_eq!(
        feed(b"\x02\x1b[1B"),
        [key(Key::Arrow(Direction::Down, Modifier::None))]
    );
}

#[test]
fn sequence_split_across_reads() {
    let mut keys = PrefixDecoder::default();
    let bytes = b"\x02\x1b[1;5A";
    for &byte in &bytes[..6] {
        assert_eq!(keys.feed(&[byte]), []);
    }
    assert_eq!(
        keys.feed(&bytes[6..]),
        [key(Key::Arrow(Direction::Up, Modifier::Ctrl))]
    );
    assert_eq!(keys.feed(b"z"), [forward(b"z")]);
}

#[test]
fn unknown_sequence_after_prefix_is_swallowed_whole() {
    assert_eq!(feed(b"\x02\x1b[15~x"), [forward(b"x")]);
    assert_eq!(feed(b"\x02\x1bqx"), [forward(b"x")]);
    assert_eq!(feed(b"\x02\x1b[1;2Ax"), [forward(b"x")]);
    assert_eq!(feed(b"\x02\x1bOPx"), [forward(b"x")]);
}

#[test]
fn overlong_csi_is_abandoned() {
    let mut bytes = b"\x02\x1b[".to_vec();
    bytes.extend([b'1'; 17]);
    bytes.push(b'A');
    let mut keys = PrefixDecoder::default();
    assert_eq!(keys.feed(&bytes), [forward(b"1A")]);
    assert_eq!(keys.feed(b"z"), [forward(b"z")]);
}

#[test]
fn multibyte_char_after_prefix_is_one_key() {
    assert_eq!(feed("\x02é".as_bytes()), [key(Key::Char('é'))]);
    let mut keys = PrefixDecoder::default();
    assert_eq!(keys.feed(b"\x02\xc3"), []);
    assert_eq!(keys.feed(b"\xa9"), [key(Key::Char('é'))]);
    assert_eq!(
        feed("\x02€x".as_bytes()),
        [key(Key::Char('€')), forward(b"x")]
    );
}

#[test]
fn broken_utf8_after_prefix_never_reaches_the_pane() {
    assert_eq!(feed(b"\x02\xc3x"), [forward(b"x")]);
    // The interrupting byte is ordinary input, so a prefix still counts.
    assert_eq!(feed(b"\x02\xe2\x82\x02d"), [key(Key::Char('d'))]);
    assert_eq!(feed(b"\x02\xe0\x80\x80x"), [forward(b"x")]);
}

#[test]
fn four_byte_char_split_across_three_reads_is_one_key() {
    let mut keys = PrefixDecoder::default();
    assert_eq!(keys.feed(b"\x02\xf0\x9f"), []);
    assert_eq!(keys.feed(b"\x98"), []);
    assert_eq!(keys.feed(b"\x80"), [key(Key::Char('😀'))]);
    assert_eq!(keys.feed(b"z"), [forward(b"z")]);
}

#[test]
fn escape_prefixed_arrow_after_prefix_is_a_meta_arrow() {
    let meta_up = key(Key::Arrow(Direction::Up, Modifier::Meta));
    assert_eq!(feed(b"\x02\x1b\x1b[A"), std::slice::from_ref(&meta_up));
    assert_eq!(feed(b"\x02\x1b\x1bOA"), std::slice::from_ref(&meta_up));
    assert_eq!(feed(b"\x02\x1b\x1b[Ax"), [meta_up.clone(), forward(b"x")]);
    let mut keys = PrefixDecoder::default();
    for &byte in b"\x02\x1b\x1b[" {
        assert_eq!(keys.feed(&[byte]), []);
    }
    assert_eq!(keys.feed(b"A"), [meta_up]);
    // Meta with another modifier is no bound key.
    assert_eq!(feed(b"\x02\x1b\x1b[1;5Ax"), [forward(b"x")]);
}

#[test]
fn prefix_after_escape_starts_a_new_key() {
    assert_eq!(feed(b"\x02\x1b\x02d"), [key(Key::Char('d'))]);
    assert_eq!(feed(b"\x02\x1b\x02\x02"), [forward(b"\x02")]);
}

#[test]
fn byte_after_two_escapes_is_swallowed() {
    assert_eq!(feed(b"\x02\x1b\x1bxy"), [forward(b"y")]);
}

#[test]
fn control_byte_aborts_a_sequence_after_prefix() {
    assert_eq!(feed(b"\x02\x1b[\x03"), [forward(b"\x03")]);
    assert_eq!(feed(b"\x02\x1b[1;\x02d"), [key(Key::Char('d'))]);
}

#[test]
fn multibyte_char_after_escape_is_swallowed_whole() {
    assert_eq!(feed(b"\x02\x1b\xc3\xa9x"), [forward(b"x")]);
    assert_eq!(feed(b"\x02\x1b\xf0\x9f\x98\x80x"), [forward(b"x")]);
    assert_eq!(feed(b"\x02\x1b\xe2\x02d"), [key(Key::Char('d'))]);
}

#[test]
fn control_byte_aborts_an_ss3_sequence_after_prefix() {
    assert_eq!(feed(b"\x02\x1bO\x02d"), [key(Key::Char('d'))]);
    assert_eq!(feed(b"\x02\x1bO\x03"), [forward(b"\x03")]);
}

#[test]
fn escape_sequences_without_prefix_are_forwarded() {
    assert_eq!(feed(b"\x1b[A"), [forward(b"\x1b[A")]);
}
