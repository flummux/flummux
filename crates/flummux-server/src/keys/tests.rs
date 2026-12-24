use std::sync::OnceLock;
use std::time::{Duration, Instant};

use flummux_config::{Config, Table};

use super::*;
use crate::bindings::{KeyTable, TableId};
use crate::format::Reading;
use crate::keys::encode::encode_key;
use crate::testing::key_table;

mod base;
mod focus;
mod mouse;
mod paste;
mod root;
mod tables;
mod taker;

fn table() -> KeyTable {
    KeyTable::defaults()
}

fn t0() -> Instant {
    static T0: OnceLock<Instant> = OnceLock::new();
    *T0.get_or_init(Instant::now)
}

fn ms(n: u64) -> Instant {
    t0() + Duration::from_millis(n)
}

fn feed(bytes: &[u8]) -> Vec<InputAction> {
    PrefixDecoder::default().feed(bytes, t0(), &table())
}

/// What a fresh decoder makes of `bytes` read at once.
fn decode_with(keys: &KeyTable, bytes: &[u8]) -> Vec<InputAction> {
    PrefixDecoder::default().feed(bytes, t0(), keys)
}

/// The actions of one step over `bytes` at `now`, the bytes it used and
/// whether the read is done.
fn step(
    d: &mut PrefixDecoder,
    bytes: &[u8],
    now: Instant,
    keys: &KeyTable,
) -> (Vec<InputAction>, usize, bool) {
    let decoded = d.decode_next(bytes, now, keys);
    (decoded.actions, decoded.used, decoded.done)
}

fn forward(bytes: &[u8]) -> InputAction {
    InputAction::Forward(bytes.to_vec())
}

/// The key `name`, looked up in `table`.
fn key_in(name: &str, table: TableId) -> InputAction {
    InputAction::Key {
        key: name.parse().expect("a valid key name"),
        table,
    }
}

fn key(name: &str) -> InputAction {
    key_in(name, TableId::PREFIX)
}

fn root_key(name: &str) -> InputAction {
    key_in(name, TableId::ROOT)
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
    let keys = KeyTable::from_specs("C-a", "`", 500, 10, &[], &specs, &mut Reading::default())
        .expect("valid prefixes");
    let mut decoder = PrefixDecoder::default();
    assert_eq!(decoder.feed(b"\x02", t0(), &keys), [forward(b"\x02")]);
    assert_eq!(decoder.feed(b"\x01c", t0(), &keys), [key("c")]);
    assert_eq!(decoder.feed(b"`c", t0(), &keys), [key("c")]);
    assert_eq!(decoder.feed(b"\x01`", t0(), &keys), [key("`")]);
    assert_eq!(decoder.feed(b"`\x01", t0(), &keys), [key("C-a")]);
}

#[test]
fn prefix_then_char_is_a_key() {
    assert_eq!(feed(b"a\x02%b"), [forward(b"a"), key("%"), forward(b"b")]);
}

#[test]
fn prefix_split_across_reads() {
    let mut keys = PrefixDecoder::default();
    assert_eq!(keys.feed(b"\x02", t0(), &table()), []);
    assert_eq!(keys.feed(b"d", t0(), &table()), [key("d")]);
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
        .flat_map(|&b| keys.feed(&[b], t0(), &table()))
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
        assert_eq!(keys.feed(&[byte], t0(), &table()), []);
    }
    assert_eq!(keys.feed(&bytes[6..], t0(), &table()), [key("C-Up")]);
    assert_eq!(keys.feed(b"z", t0(), &table()), [forward(b"z")]);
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
    assert_eq!(keys.feed(&bytes, t0(), &table()), [forward(b"1A")]);
    assert_eq!(keys.feed(b"z", t0(), &table()), [forward(b"z")]);
}

#[test]
fn multibyte_char_after_prefix_is_one_key() {
    assert_eq!(feed("\x02é".as_bytes()), [key("é")]);
    let mut keys = PrefixDecoder::default();
    assert_eq!(keys.feed(b"\x02\xc3", t0(), &table()), []);
    assert_eq!(keys.feed(b"\xa9", t0(), &table()), [key("é")]);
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
    assert_eq!(keys.feed(b"\x02\xf0\x9f", t0(), &table()), []);
    assert_eq!(keys.feed(b"\x98", t0(), &table()), []);
    assert_eq!(keys.feed(b"\x80", t0(), &table()), [key("😀")]);
    assert_eq!(keys.feed(b"z", t0(), &table()), [forward(b"z")]);
}

#[test]
fn escape_prefixed_arrow_after_prefix_is_a_meta_arrow() {
    let meta_up = key("M-Up");
    assert_eq!(feed(b"\x02\x1b\x1b[A"), std::slice::from_ref(&meta_up));
    assert_eq!(feed(b"\x02\x1b\x1bOA"), std::slice::from_ref(&meta_up));
    assert_eq!(feed(b"\x02\x1b\x1b[Ax"), [meta_up.clone(), forward(b"x")]);
    let mut keys = PrefixDecoder::default();
    for &byte in b"\x02\x1b\x1b[" {
        assert_eq!(keys.feed(&[byte], t0(), &table()), []);
    }
    assert_eq!(keys.feed(b"A", t0(), &table()), [meta_up]);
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

const C_UP: &[u8] = b"\x1b[1;5A";

/// The default bindings with `escape-time` 0 and a repeat time of 500 ms.
fn table_without_escape_time() -> KeyTable {
    let specs = Config::default().bindings().expect("the defaults flatten");
    KeyTable::from_specs("C-b", "none", 500, 0, &[], &specs, &mut Reading::default())
        .expect("valid table")
}

/// A decoder that has just seen `C-b C-Up` at `t0`, under a table whose
/// repeat time is `repeat_time` ms.
fn after_repeatable(repeat_time: u32) -> (PrefixDecoder, KeyTable) {
    let specs = Config::default().bindings().expect("the defaults flatten");
    let keys = KeyTable::from_specs(
        "C-b",
        "none",
        repeat_time,
        10,
        &[],
        &specs,
        &mut Reading::default(),
    )
    .expect("valid table");
    let mut decoder = PrefixDecoder::default();
    assert_eq!(decoder.feed(b"\x02\x1b[1;5A", ms(0), &keys), [key("C-Up")]);
    (decoder, keys)
}

/// What `decoder` makes of `bytes` arriving `at` ms after `t0`.
fn at(
    decoder: &mut PrefixDecoder,
    keys: &KeyTable,
    ms_after: u64,
    bytes: &[u8],
) -> Vec<InputAction> {
    decoder.feed(bytes, ms(ms_after), keys)
}

/// Asserts that `bytes`, arriving `ms_after` after `C-b C-Up` under a repeat
/// time of `repeat_time`, decode to `expected`.
fn assert_after_repeatable(
    repeat_time: u32,
    ms_after: u64,
    bytes: &[u8],
    expected: &[InputAction],
) {
    let (mut d, keys) = after_repeatable(repeat_time);
    assert_eq!(at(&mut d, &keys, ms_after, bytes), expected);
}

#[test]
fn repeat_key_within_time_needs_no_prefix() {
    assert_after_repeatable(500, 400, C_UP, &[key("C-Up")]);
}

#[test]
fn repeat_deadline_extends_from_last_key() {
    let (mut d, keys) = after_repeatable(500);
    for ms_after in [400, 800] {
        assert_eq!(at(&mut d, &keys, ms_after, C_UP), [key("C-Up")]);
    }
}

#[test]
fn repeat_expires() {
    assert_after_repeatable(500, 501, C_UP, &[forward(C_UP)]);
}

#[test]
fn non_repeat_key_ends_repeat_and_reaches_pane() {
    let (mut d, keys) = after_repeatable(500);
    assert_eq!(at(&mut d, &keys, 10, b"x"), [forward(b"x")]);
    assert_eq!(at(&mut d, &keys, 20, C_UP), [forward(C_UP)]);
}

#[test]
fn non_repeat_binding_does_not_enter_repeat() {
    let (mut d, keys) = after_repeatable(500);
    assert_eq!(at(&mut d, &keys, 10, b"\x02c"), [key("c")]);
    assert_eq!(at(&mut d, &keys, 20, b"c"), [forward(b"c")]);
}

#[test]
fn split_key_uses_first_byte_time() {
    let (mut d, keys) = after_repeatable(500);
    assert_eq!(at(&mut d, &keys, 495, b"\x1b"), []);
    assert_eq!(at(&mut d, &keys, 504, b"[1;5A"), [key("C-Up")]);
}

#[test]
fn partial_sequence_in_repeat_window_is_forwarded_at_the_deadline() {
    let (mut d, keys) = after_repeatable(500);
    assert_eq!(at(&mut d, &keys, 100, b"\x1b["), []);
    assert_eq!(d.deadline(), Some(ms(110)));
    assert_eq!(d.expire(ms(110), &keys), [forward(b"\x1b[")]);
    assert_eq!(at(&mut d, &keys, 120, C_UP), [forward(C_UP)]);
}

#[test]
fn split_repeat_key_finishing_before_the_deadline_is_still_a_key() {
    let (mut d, keys) = after_repeatable(500);
    assert_eq!(at(&mut d, &keys, 100, b"\x1b[1;"), []);
    assert_eq!(d.deadline(), Some(ms(110)));
    assert_eq!(at(&mut d, &keys, 105, b"5A"), [key("C-Up")]);
    assert_eq!(d.deadline(), None);
    assert_eq!(at(&mut d, &keys, 106, b"\x02\x1b["), []);
    assert_eq!(
        d.deadline(),
        Some(ms(116)),
        "the earlier hold must not carry over"
    );
}

#[test]
fn partial_sequence_in_repeat_window_is_held_at_least_1_ms_with_escape_time_zero() {
    let keys = table_without_escape_time();
    let mut d = PrefixDecoder::default();
    assert_eq!(d.feed(b"\x02\x1b[1;5A", ms(0), &keys), [key("C-Up")]);
    assert_eq!(d.feed(b"\x1b[", ms(100), &keys), []);
    assert_eq!(d.deadline(), Some(ms(101)));
    assert_eq!(d.expire(ms(101), &keys), [forward(b"\x1b[")]);
}

/// The start of a sequence, and the key it is when nothing follows it.
const INTRODUCERS: [(&[u8], &str); 2] = [(b"\x1b[", "M-["), (b"\x1bO", "M-O")];

#[test]
fn an_introducer_alone_after_the_prefix_is_a_meta_key_after_escape_time() {
    let keys = table();
    for (typed, name) in INTRODUCERS {
        let mut d = PrefixDecoder::default();
        assert_eq!(d.feed(b"\x02", ms(0), &keys), []);
        assert_eq!(d.feed(typed, ms(100), &keys), [], "{name}");
        assert_eq!(d.deadline(), Some(ms(110)), "{name}");
        assert_eq!(d.expire(ms(109), &keys), [], "{name}");
        assert_eq!(d.expire(ms(110), &keys), [key(name)], "{name}");
        assert_eq!(d.deadline(), None, "{name}");
        assert_eq!(
            d.feed(b"123 ls", ms(5000), &keys),
            [forward(b"123 ls")],
            "{name}"
        );
    }
}

#[test]
fn an_introducer_bound_to_repeat_repeats_in_its_window() {
    let extra = [(Table::Prefix, "M-[", "resize-pane -U", true)];
    let keys = key_table("C-b", "none", 10, &extra);
    let mut d = PrefixDecoder::default();
    for (typed, read_at) in [(&b"\x02\x1b["[..], 0), (b"\x1b[", 100)] {
        assert_eq!(d.feed(typed, ms(read_at), &keys), []);
        assert_eq!(d.expire(ms(read_at + 10), &keys), [key("M-[")]);
    }
}

#[test]
fn a_sequence_cut_off_after_the_prefix_is_swallowed_after_escape_time() {
    let keys = table();
    for typed in [
        &b"\x1b[1;"[..],
        b"\x1b[<0;1",
        b"\xc3",
        b"\x1b\x1b[",
        b"\x1b\x1bO",
        b"\x1b\x1b\xc3",
    ] {
        let mut d = PrefixDecoder::default();
        assert_eq!(d.feed(&[b"\x02", typed].concat(), ms(0), &keys), []);
        assert_eq!(d.deadline(), Some(ms(10)), "{typed:?}");
        assert_eq!(d.expire(ms(10), &keys), [], "{typed:?}");
        assert_eq!(d.feed(b"ls", ms(20), &keys), [forward(b"ls")], "{typed:?}");
    }
}

/// A decoder holding an Escape typed after the prefix at `t0`.
fn holding_escape() -> (PrefixDecoder, KeyTable) {
    let keys = table();
    let mut d = PrefixDecoder::default();
    assert_eq!(d.deadline(), None);
    assert_eq!(d.feed(b"\x02\x1b", ms(0), &keys), []);
    (d, keys)
}

#[test]
fn lone_escape_after_prefix_is_escape_key_after_escape_time() {
    let (mut d, keys) = holding_escape();
    assert_eq!(d.deadline(), Some(ms(10)));
    assert_eq!(d.expire(ms(9), &keys), []);
    assert_eq!(d.expire(ms(10), &keys), [key("Escape")]);
    assert_eq!(d.deadline(), None);
    assert_eq!(d.feed(b"x", ms(11), &keys), [forward(b"x")]);
}

#[test]
fn two_escapes_after_prefix_are_meta_escape() {
    let (mut d, keys) = holding_escape();
    assert_eq!(d.feed(b"\x1b", ms(5), &keys), []);
    assert_eq!(d.deadline(), Some(ms(15)));
    assert_eq!(d.expire(ms(15), &keys), [key("M-Escape")]);
}

#[test]
fn escape_then_bracket_in_one_read_is_a_sequence() {
    assert_eq!(feed(b"\x02\x1b[A"), [key("Up")]);
    assert_eq!(feed(b"\x02\x1bx"), [key("M-x")]);
}

#[test]
fn expire_does_nothing_when_nothing_is_held() {
    let keys = table();
    let mut d = PrefixDecoder::default();
    assert_eq!(d.expire(ms(1000), &keys), []);
    assert_eq!(d.feed(b"\x02", ms(0), &keys), []);
    assert_eq!(d.deadline(), None);
    assert_eq!(d.expire(ms(1000), &keys), []);
    assert_eq!(d.feed(b"c", ms(2000), &keys), [key("c")]);
}

#[test]
fn lone_escape_in_repeat_window_reaches_pane_after_escape_time() {
    let (mut d, keys) = after_repeatable(500);
    assert_eq!(at(&mut d, &keys, 100, b"\x1b"), []);
    assert_eq!(d.deadline(), Some(ms(110)));
    assert_eq!(d.expire(ms(110), &keys), [forward(b"\x1b")]);
    assert_eq!(at(&mut d, &keys, 120, C_UP), [forward(C_UP)]);
}

#[test]
fn input_after_escape_time_finds_the_escape_already_expired() {
    let (mut d, keys) = holding_escape();
    assert_eq!(d.feed(b"x", ms(200), &keys), [key("Escape"), forward(b"x")]);
    assert_eq!(d.deadline(), None);
    assert_eq!(d.feed(b"\x02\x1b", ms(300), &keys), []);
    assert_eq!(d.feed(b"x", ms(309), &keys), [key("M-x")]);
}

#[test]
fn prefix_then_control_punctuation_is_that_key() {
    let pairs = [
        (b"\x1c", "C-\\"),
        (b"\x1d", "C-]"),
        (b"\x1e", "C-^"),
        (b"\x1f", "C-_"),
        (b"\x00", "C-@"),
        (b"\x7f", "C-?"),
    ];
    for (byte, name) in pairs {
        assert_eq!(feed(&[&b"\x02"[..], byte].concat()), [key(name)], "{name}");
    }
}

#[test]
fn escape_time_zero_still_holds_an_escape_after_the_prefix_1_ms() {
    let keys = table_without_escape_time();
    let mut d = PrefixDecoder::default();
    assert_eq!(d.feed(b"\x02\x1b", ms(0), &keys), []);
    assert_eq!(d.deadline(), Some(ms(1)));
    assert_eq!(d.expire(ms(0), &keys), []);
    assert_eq!(d.expire(ms(1), &keys), [key("Escape")]);
}

#[test]
fn sequence_after_the_prefix_split_across_reads_is_one_key_with_escape_time_zero() {
    let keys = table_without_escape_time();
    assert!(!keys.decodes_all(), "the root table must be empty");
    let mut d = PrefixDecoder::default();
    assert_eq!(d.feed(b"\x02\x1b", ms(0), &keys), []);
    assert_eq!(d.feed(b"[A", ms(0), &keys), [key("Up")]);
}

#[test]
fn repeat_time_zero_disables() {
    assert_after_repeatable(0, 0, C_UP, &[forward(C_UP)]);
}

#[test]
fn prefix_during_repeat_starts_a_new_prefix() {
    assert_after_repeatable(500, 10, b"\x02c", &[key("c")]);
}

#[test]
fn aborted_repeat_key_forwards_what_was_typed() {
    for typed in [&b"\x1b[99~"[..], b"\x1b[\x03", b"\x1bOz", b"\x1b[1;9A"] {
        let (mut d, keys) = after_repeatable(500);
        assert_eq!(at(&mut d, &keys, 10, typed), [forward(typed)], "{typed:?}");
    }
}

#[test]
fn reset_drops_a_prefix_and_a_repeat() {
    let (mut d, keys) = after_repeatable(500);
    d.reset();
    assert_eq!(at(&mut d, &keys, 10, C_UP), [forward(C_UP)]);
    at(&mut d, &keys, 20, b"\x02");
    d.reset();
    assert_eq!(at(&mut d, &keys, 30, b"c"), [forward(b"c")]);
}

#[test]
fn encode_round_trips_through_decoder() {
    let keys = table();
    let names = [
        "C-h", "C-\\", "C-_", "Up", "M-x", "F5", "S-Left", "Escape", "›", "F2", "C-M-Home", "BTab",
        "DC", "M-Escape", "M-[", "M-O",
    ];
    for name in names {
        let wanted: Key = name.parse().expect("a valid key name");
        for app_cursor in [false, true] {
            let modes = flummux_protocol::TermModes {
                app_cursor,
                ..Default::default()
            };
            let mut typed = vec![0x02];
            typed.extend(encode_key(wanted, modes));
            let mut decoder = PrefixDecoder::default();
            let mut actions = decoder.feed(&typed, ms(0), &keys);
            actions.extend(decoder.expire(ms(1000), &keys));
            assert_eq!(actions, [key(name)], "{name} app_cursor={app_cursor}");
        }
    }
}

#[test]
fn app_cursor_arrows() {
    let app = flummux_protocol::TermModes {
        app_cursor: true,
        ..Default::default()
    };
    let up: Key = "Up".parse().expect("a valid key name");
    assert_eq!(encode_key(up, app), b"\x1bOA");
    assert_eq!(
        encode_key(up, flummux_protocol::TermModes::default()),
        b"\x1b[A"
    );
    let shifted: Key = "S-Up".parse().expect("a valid key name");
    assert_eq!(encode_key(shifted, app), b"\x1b[1;2A");
}

#[test]
fn backspace_sends_the_pane_erase_character() {
    let keypad = flummux_protocol::TermModes {
        app_cursor: true,
        app_keypad: true,
        bracketed_paste: true,
    };
    for modes in [flummux_protocol::TermModes::default(), keypad] {
        assert_eq!(
            encode_key("BSpace".parse().expect("a valid key name"), modes),
            [flummux_pty::ERASE]
        );
    }
}
