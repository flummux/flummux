//! Keys typed without the prefix, and input decoded only when they exist.

use flummux_config::Table;

use super::*;
use crate::testing::key_table;

/// The default bindings plus these `[root-bindings]` entries.
fn rooted(root: &[(&str, &str)], escape_time_ms: u32) -> KeyTable {
    let extra: Vec<_> = root
        .iter()
        .map(|&(k, c)| (Table::Root, k, c, false))
        .collect();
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

/// A decoder holding `read`, typed at `t0` under these root bindings with an
/// `escape-time` of 10 ms; nothing came out of it.
fn holding(root: &[(&str, &str)], read: &[u8]) -> (PrefixDecoder, KeyTable) {
    let keys = rooted(root, 10);
    let mut d = PrefixDecoder::default();
    assert_eq!(d.feed(read, ms(0), &keys), []);
    (d, keys)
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
fn escape_held_for_escape_time_whatever_the_root_bindings() {
    for binding in [("C-\\", "select-pane -l"), ("M-h", "select-pane -L")] {
        let (mut d, keys) = holding(&[binding], b"\x1b");
        assert_eq!(d.deadline(), Some(ms(10)), "{binding:?}");
        assert_eq!(d.expire(ms(10), &keys), [forward(b"\x1b")]);
    }
    let meta_h = typed(&[("M-h", "select-pane -L")], &[b"\x1bh"]);
    assert_eq!(meta_h, [root_key("M-h")]);
}

#[test]
fn escape_sequence_split_across_reads_does_not_fire_a_binding() {
    let root = [("A", "select-pane -l")];
    for (first, rest) in [
        (&b"\x1b"[..], &b"[A"[..]),
        (b"\x1b[", b"A"),
        (b"\x1b[1;", b"5A"),
        (b"\x1bO", b"A"),
    ] {
        let (mut d, keys) = holding(&root, first);
        let mut whole = first.to_vec();
        whole.extend(rest);
        assert_eq!(d.feed(rest, ms(1), &keys), [forward(&whole)], "{whole:?}");
    }
}

#[test]
fn escape_sequence_split_across_reads_is_held_with_escape_time_zero() {
    let keys = rooted(&[("A", "select-pane -l")], 0);
    let mut d = PrefixDecoder::default();
    assert_eq!(d.feed(b"\x1b", ms(0), &keys), []);
    assert_eq!(d.feed(b"[A", ms(0), &keys), [forward(b"\x1b[A")]);
}

#[test]
fn bound_key_after_an_expired_escape_fires() {
    let (mut d, keys) = holding(&[("A", "select-pane -l")], b"\x1b");
    assert_eq!(
        d.feed(b"A", ms(20), &keys),
        [forward(b"\x1b"), root_key("A")]
    );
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
            (Table::Root, "C-\\", "select-pane -l", false),
            (Table::Prefix, "›", "select-pane -l", false),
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
fn stray_high_byte_is_not_a_latin1_key() {
    let root = [("©", "resize-pane -Z")];
    assert_eq!(typed(&root, &[b"\xa9"]), [forward(b"\xa9")]);
    assert_eq!(typed(&root, &["©".as_bytes()]), [root_key("©")]);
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
    let extra = [(Table::Root, "C-\\", "select-pane -l", true)];
    let keys = key_table("C-b", "none", 10, &extra);
    let mut d = PrefixDecoder::default();
    assert_eq!(d.feed(b"\x1c", ms(0), &keys), [root_key("C-\\")]);
    assert_eq!(d.feed(b"%", ms(10), &keys), [forward(b"%")]);
}

#[test]
fn partial_sequence_is_forwarded_when_escape_time_passes() {
    let (mut d, keys) = holding(&[("M-h", "select-pane -L")], b"\x1b[1;");
    assert_eq!(d.deadline(), Some(ms(10)));
    assert_eq!(d.expire(ms(10), &keys), [forward(b"\x1b[1;")]);
    assert_eq!(d.deadline(), None);
    assert_eq!(d.feed(b"9A", ms(20), &keys), [forward(b"9A")]);
}

#[test]
fn late_input_does_not_join_a_partial_sequence() {
    let root = [("M-O", "select-pane -L"), ("Up", "select-pane -U")];
    let (mut d, keys) = holding(&root, b"\x1bO");
    assert_eq!(d.deadline(), Some(ms(10)));
    assert_eq!(
        d.feed(b"A", ms(1000), &keys),
        [root_key("M-O"), forward(b"A")]
    );
}

#[test]
fn partial_multibyte_character_times_out() {
    let lead = &"é".as_bytes()[..1];
    let (mut d, keys) = holding(&[("C-\\", "select-pane -l")], lead);
    assert_eq!(d.deadline(), Some(ms(10)));
    assert_eq!(d.expire(ms(10), &keys), [forward(lead)]);
}

#[test]
fn escape_then_bound_byte_in_one_read_is_one_unbound_key() {
    let actions = typed(&[("C-\\", "select-pane -l")], &[b"\x1b\x1c"]);
    assert_eq!(actions, [forward(b"\x1b\x1c")]);
    let actions = typed(&[("[", "select-pane -l")], &[b"\x1b[A"]);
    assert_eq!(actions, [forward(b"\x1b[A")]);
}

#[test]
fn reset_returns_the_bytes_of_a_half_typed_root_key() {
    let (mut d, _) = holding(&[("M-h", "select-pane -L")], b"\x1b[1;");
    assert_eq!(d.reset(), [forward(b"\x1b[1;")]);
    assert_eq!(d.deadline(), None);
    assert_eq!(d.reset(), []);
}

#[test]
fn an_introducer_alone_fires_its_root_binding_after_escape_time() {
    let root = [("M-[", "select-pane -L"), ("M-O", "select-pane -R")];
    for (typed, name) in INTRODUCERS {
        let (mut d, keys) = holding(&root, typed);
        assert_eq!(d.deadline(), Some(ms(10)), "{name}");
        assert_eq!(d.expire(ms(10), &keys), [root_key(name)], "{name}");
        assert_eq!(d.feed(b"x", ms(20), &keys), [forward(b"x")], "{name}");
        let arrow = [typed, b"A"].concat();
        assert_eq!(d.feed(&arrow, ms(30), &keys), [forward(&arrow)], "{name}");
    }
}

#[test]
fn an_unbound_introducer_alone_is_forwarded_after_escape_time() {
    for (typed, name) in INTRODUCERS {
        let (mut d, keys) = holding(&[("M-h", "select-pane -L")], typed);
        assert_eq!(d.expire(ms(10), &keys), [forward(typed)], "{name}");
    }
}

#[test]
fn escape_then_an_introducer_is_not_its_key() {
    let root = [("M-[", "select-pane -L"), ("M-O", "select-pane -R")];
    for (typed, name) in INTRODUCERS {
        let twice = [b"\x1b", typed].concat();
        let (mut d, keys) = holding(&root, &twice);
        assert_eq!(d.expire(ms(10), &keys), [forward(&twice)], "{name}");
    }
}
