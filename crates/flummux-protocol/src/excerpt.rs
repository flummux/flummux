//! Bounded quotes of a caller's text, for error messages.

use std::borrow::Cow;

/// How many characters of a caller's text [`excerpt`] keeps.
const EXCERPT_CHARS: usize = 32;

/// `text` cut to its first 32 characters, marked with `…`
/// when it was longer, so an error that quotes a caller's text stays small
/// however long that text is. The server and the bridge both quote a
/// caller's text through this, so their errors are bounded alike.
pub fn excerpt(text: &str) -> Cow<'_, str> {
    match text.char_indices().nth(EXCERPT_CHARS) {
        Some((cut, _)) => Cow::Owned(format!("{}…", &text[..cut])),
        None => Cow::Borrowed(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_excerpt_keeps_32_characters_and_marks_a_cut() {
        assert_eq!(excerpt(&"é".repeat(32)), "é".repeat(32));
        assert_eq!(excerpt(&"é".repeat(33)), format!("{}…", "é".repeat(32)));
        assert_eq!(excerpt(""), "");
    }
}
