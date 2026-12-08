//! Setting the host terminal's clipboard.

/// The standard base64 alphabet (RFC 4648, section 4).
const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Appends to `out` the OSC 52 sequence that sets the host terminal's
/// clipboard (selection `c`) to `text`: `ESC ] 52 ; c ; BASE64 BEL`, with
/// `text` in padded standard base64.
pub(crate) fn osc52(text: &str, out: &mut Vec<u8>) {
    out.extend_from_slice(b"\x1b]52;c;");
    for chunk in text.as_bytes().chunks(3) {
        let [a, b, c] = [0, 1, 2].map(|i| usize::from(chunk.get(i).copied().unwrap_or(0)));
        let bits = (a << 16) | (b << 8) | c;
        for sextet in 0..4 {
            out.push(if sextet <= chunk.len() {
                BASE64[(bits >> (18 - 6 * sextet)) & 0x3f]
            } else {
                b'='
            });
        }
    }
    out.push(b'\x07');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osc52_is_base64_between_the_introducer_and_bel() {
        let mut out = Vec::new();
        osc52("", &mut out);
        assert_eq!(out, b"\x1b]52;c;\x07");
        for (text, b64) in [
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("héllo\n", "aMOpbGxvCg=="),
            ("\u{ff}\u{3ff}", "w7/Pvw=="),
            (">>>", "Pj4+"),
        ] {
            let mut out = Vec::new();
            osc52(text, &mut out);
            assert_eq!(out, format!("\x1b]52;c;{b64}\x07").into_bytes(), "{text:?}");
        }
    }

    #[test]
    fn osc52_appends_to_what_is_there() {
        let mut out = b"x".to_vec();
        osc52("hi", &mut out);
        assert_eq!(out, b"x\x1b]52;c;aGk=\x07");
    }
}
