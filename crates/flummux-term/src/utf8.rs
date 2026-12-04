//! Where a read cuts a UTF-8 character in two.

/// The longest proper prefix of a UTF-8 character: a four-byte lead byte
/// and two continuation bytes.
const MAX_PREFIX: usize = 3;

/// How many bytes at the end of `bytes` begin a UTF-8 character without
/// completing it: a lead byte followed by fewer continuation bytes than it
/// needs. Zero if `bytes` ends any other way, invalid bytes included.
pub(crate) fn incomplete_tail(bytes: &[u8]) -> usize {
    let start = bytes.len().saturating_sub(MAX_PREFIX);
    let Some(lead) = bytes[start..].iter().rposition(|&b| !is_continuation(b)) else {
        return 0;
    };
    let tail = &bytes[start + lead..];
    match std::str::from_utf8(tail) {
        Err(e) if e.valid_up_to() == 0 && e.error_len().is_none() => tail.len(),
        _ => 0,
    }
}

/// Whether `b` can only continue a UTF-8 character.
fn is_continuation(b: u8) -> bool {
    b & 0xc0 == 0x80
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_complete_or_ascii_end_holds_nothing_back() {
        assert_eq!(incomplete_tail(b""), 0);
        assert_eq!(incomplete_tail(b"abc"), 0);
        assert_eq!(incomplete_tail("a中".as_bytes()), 0);
        assert_eq!(incomplete_tail("😀".as_bytes()), 0);
    }

    #[test]
    fn every_proper_prefix_is_held_back() {
        for c in ['é', '中', '😀'] {
            let mut buf = [0; 4];
            let bytes = c.encode_utf8(&mut buf).as_bytes();
            for len in 1..bytes.len() {
                let input = [b"x".as_slice(), &bytes[..len]].concat();
                assert_eq!(incomplete_tail(&input), len, "{c} cut at {len}");
            }
        }
    }

    #[test]
    fn invalid_bytes_are_not_held_back() {
        assert_eq!(incomplete_tail(b"a\xff"), 0);
        assert_eq!(incomplete_tail(b"a\x80"), 0);
        assert_eq!(incomplete_tail(b"\xe4\x41"), 0);
        assert_eq!(incomplete_tail(b"\xc0"), 0);
        assert_eq!(incomplete_tail(b"\xed\xa0"), 0);
    }
}
