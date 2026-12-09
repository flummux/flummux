//! The text a program puts on the clipboard with OSC 52.
//!
//! The rules follow xterm, with what flummux does not do left out:
//!
//! - `OSC 52 ; SEL ; DATA` puts the text `DATA` encodes, in standard base64
//!   (RFC 4648, padded or not, no white space), on the clipboard. The
//!   selection `SEL` is accepted and not acted on.
//! - A query (`?`) is never answered, so a program cannot read what a person
//!   copied. It, an empty `DATA`, `DATA` that is not base64 and text that is
//!   not UTF-8 are ignored.
//! - An OSC string that filled the parser's limit may have been cut short,
//!   so it is ignored too: what reaches the clipboard is always what the
//!   program sent.

use crate::terminal::{Emulator, filled};

/// Acts on one OSC string, already split at `;`, when it sets the
/// clipboard: the text waits to be taken, replacing any not yet taken.
pub(crate) fn osc(emu: &mut Emulator, params: &[&[u8]]) {
    if let Some(text) = decode(params, filled(params)) {
        emu.clipboard = Some(text);
    }
}

/// The text an OSC 52 string puts on the clipboard, or `None` if it is not
/// one or is to be ignored. `filled` is whether the string filled the
/// parser's limit.
pub(crate) fn decode(params: &[&[u8]], filled: bool) -> Option<String> {
    let [code, _selection, data] = params else {
        return None;
    };
    if *code != b"52" || filled {
        return None;
    }
    String::from_utf8(base64(data)?)
        .ok()
        .filter(|text| !text.is_empty())
}

/// Decodes standard base64, padded or not. Anything else, white space
/// included, is `None`.
fn base64(data: &[u8]) -> Option<Vec<u8>> {
    let unpadded = match data {
        [rest @ .., b'=', b'='] | [rest @ .., b'='] if data.len().is_multiple_of(4) => rest,
        _ => data,
    };
    if unpadded.len() % 4 == 1 {
        return None;
    }
    let mut bytes = Vec::with_capacity(unpadded.len() / 4 * 3 + 2);
    for group in unpadded.chunks(4) {
        let mut bits = 0u32;
        for &digit in group {
            bits = (bits << 6) | u32::from(sextet(digit)?);
        }
        bits <<= 6 * (4 - group.len());
        bytes.extend_from_slice(&bits.to_be_bytes()[1..group.len()]);
    }
    Some(bytes)
}

/// The six bits base64 digit `digit` stands for.
fn sextet(digit: u8) -> Option<u8> {
    match digit {
        b'A'..=b'Z' => Some(digit - b'A'),
        b'a'..=b'z' => Some(digit - b'a' + 26),
        b'0'..=b'9' => Some(digit - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::decode;
    use crate::terminal::OSC_LIMIT;
    use crate::testing::{term, text};

    /// An OSC 52 for selection `c` carrying `payload`, ended by ST.
    fn osc52(payload: &[u8]) -> Vec<u8> {
        let mut bytes = b"\x1b]52;c;".to_vec();
        bytes.extend_from_slice(payload);
        bytes.extend_from_slice(b"\x1b\\");
        bytes
    }

    #[test]
    fn decode_takes_valid_utf8_base64_only() {
        let cases: [(&[&[u8]], Option<&str>); 14] = [
            (&[b"52", b"c", b"aGk="], Some("hi")),
            (&[b"52", b"", b"aGk="], Some("hi")),
            (&[b"52", b"p", b"aGk"], Some("hi")),
            (&[b"52", b"c", b"aGVsbG8="], Some("hello")),
            (&[b"52", b"c", b"w6k="], Some("é")),
            (&[b"52", b"c", b"?"], None),
            (&[b"52", b"c", b""], None),
            (&[b"52", b"c", b"a$=="], None),
            (&[b"52", b"c", b"aG=k"], None),
            (&[b"52", b"c", b"aGk =\n"], None),
            (&[b"52", b"c", b"/w=="], None),
            (&[b"52", b"c"], None),
            (&[b"2", b"c", b"aGk="], None),
            (&[b"52", b"c", b"aGk=", b"x"], None),
        ];
        for (params, want) in cases {
            assert_eq!(decode(params, false).as_deref(), want, "{params:?}");
        }
        let filled: &[&[u8]] = &[b"52", b"c", b"aGk="];
        assert_eq!(decode(filled, true), None);
    }

    #[test]
    fn clipboard_osc_is_taken_once() {
        let mut t = term(10, 2, b"\x1b]52;c;aGk=\x07");
        assert_eq!(t.take_clipboard().as_deref(), Some("hi"));
        assert_eq!(t.take_clipboard(), None);
        t.feed(b"\x1b]52;c;b25l\x07\x1b]52;c;dHdv\x1b\\");
        assert_eq!(t.take_clipboard().as_deref(), Some("two"));
    }

    #[test]
    fn a_query_or_a_bad_payload_leaves_nothing_to_take() {
        let mut t = term(10, 2, b"\x1b]52;c;aGk=\x07\x1b]52;c;?\x07\x1b]52;c;%%\x07");
        assert_eq!(t.take_clipboard().as_deref(), Some("hi"));
        t.feed(b"\x1b]52;c;?\x07\x1b]52;c;/w==\x07");
        assert_eq!(t.take_clipboard(), None);
    }

    #[test]
    fn a_reset_keeps_a_clipboard_not_yet_taken() {
        let mut t = term(10, 2, b"\x1b]52;c;aGk=\x07\x1bc");
        assert_eq!(t.take_clipboard().as_deref(), Some("hi"));
    }

    #[test]
    fn clipboard_osc_that_fills_the_buffer_is_ignored() {
        let mut t = term(10, 2, &osc52(&vec![b'Y'; OSC_LIMIT]));
        assert_eq!(t.take_clipboard(), None);
        t.feed(b"x");
        assert_eq!(text(&t, 0), "x");
    }

    #[test]
    fn clipboard_osc_near_the_limit_is_kept() {
        let groups = (OSC_LIMIT - b"52c".len()) / 4;
        let mut t = term(10, 2, &osc52(&b"YWFh".repeat(groups)));
        let text = t.take_clipboard().unwrap();
        assert_eq!(text.len(), 49_149);
        assert!(text.bytes().all(|b| b == b'a'));
    }
}
