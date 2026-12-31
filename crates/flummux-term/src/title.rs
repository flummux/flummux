//! The title a program sets for its pane with OSC 0 and OSC 2.
//!
//! The rules follow xterm and tmux:
//!
//! - OSC 0 and OSC 2 set the title to the text after the first `;`, which is
//!   empty when there is none. OSC 1, the icon name, is ignored. The parser
//!   keeps at most 16 OSC parameters, so a title keeps its first 15 parts:
//!   the text from its 15th `;` on is dropped.
//! - A reset (RIS) keeps the title, and the primary and alternate screens
//!   share it, as xterm and tmux do.
//! - Text that is not valid UTF-8 leaves the title as it was, as tmux does,
//!   except when the OSC string filled the parser's limit and ends in an
//!   incomplete character: the limit may have cut that character in two, so
//!   it is dropped and the whole characters before it kept. A shorter
//!   string that ends in an incomplete character was sent that way, and
//!   leaves the title as it was.
//! - The title is at most [`MAX_TITLE_BYTES`] bytes, cut at a character
//!   boundary.

use crate::terminal::{Emulator, filled};

/// The most bytes a title keeps.
pub const MAX_TITLE_BYTES: usize = 1024;

/// Acts on one OSC string, already split at `;`, when it sets the title.
pub(crate) fn osc(emu: &mut Emulator, params: &[&[u8]]) {
    if !matches!(params.first(), Some(&(b"0" | b"2"))) {
        return;
    }
    if let Some(title) = bounded(params[1..].join(&b';'), filled(params)) {
        emu.title = title;
    }
}

/// `text` as UTF-8, at most [`MAX_TITLE_BYTES`] bytes of it, cut at a
/// character boundary. `None` if it is not UTF-8, except that if `cut`, so
/// that its end may be missing, a last character that is incomplete is left
/// out.
pub(crate) fn bounded(text: Vec<u8>, cut: bool) -> Option<String> {
    let mut text = match String::from_utf8(text) {
        Ok(text) => text,
        Err(e) if cut && e.utf8_error().error_len().is_none() => e
            .as_bytes()
            .utf8_chunks()
            .next()
            .map_or_else(String::new, |chunk| chunk.valid().to_owned()),
        Err(_) => return None,
    };
    let mut end = text.len().min(MAX_TITLE_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::MAX_TITLE_BYTES;
    use crate::Terminal;
    use crate::terminal::OSC_LIMIT;
    use crate::testing::term;

    fn title_after(t: &mut Terminal, bytes: &[u8]) -> String {
        t.feed(bytes);
        t.title().to_owned()
    }

    #[test]
    fn osc_0_and_2_set_the_title() {
        let mut t = term(20, 4, b"");
        assert_eq!(t.title(), "");
        assert_eq!(title_after(&mut t, b"\x1b]2;build\x07"), "build");
        assert_eq!(title_after(&mut t, b"\x1b]0;edit\x1b\\"), "edit");
        assert_eq!(title_after(&mut t, b"\x1b]1;icon\x07"), "edit");
        assert_eq!(title_after(&mut t, b"\x1b]2;a;b\x07"), "a;b");
        assert_eq!(title_after(&mut t, b"\x1b]2;\x07"), "");
        t.feed(b"\x1b]2;x\x07");
        assert_eq!(title_after(&mut t, b"\x1b]2\x07"), "");
        t.feed(b"\x1b]2;ab");
        assert_eq!(title_after(&mut t, b"c\x07"), "abc");
        assert_eq!(title_after(&mut t, b"\x1b]2;a\tb\x07"), "ab");
    }

    /// An OSC 2 setting the title to `text`, ended by BEL.
    fn set_title(text: &[u8]) -> Vec<u8> {
        let mut bytes = b"\x1b]2;".to_vec();
        bytes.extend_from_slice(text);
        bytes.push(7);
        bytes
    }

    #[test]
    fn a_hostile_title_is_bounded_or_ignored() {
        let mut t = term(20, 4, b"");
        assert_eq!(title_after(&mut t, b"\x1b]2;ok\x07"), "ok");
        assert_eq!(title_after(&mut t, b"\x1b]2;a\xffb\x07"), "ok");

        let most = "a".repeat(MAX_TITLE_BYTES);
        assert_eq!(title_after(&mut t, &set_title(most.as_bytes())), most);
        let long = "a".repeat(2 * MAX_TITLE_BYTES);
        assert_eq!(title_after(&mut t, &set_title(long.as_bytes())), most);
        let split = format!("{}é", "a".repeat(MAX_TITLE_BYTES - 1));
        let shorter = "a".repeat(MAX_TITLE_BYTES - 1);
        assert_eq!(title_after(&mut t, &set_title(split.as_bytes())), shorter);

        let mut semicolons = b"\x1b]2;".to_vec();
        for _ in 0..1000 {
            semicolons.extend(b"a;");
        }
        semicolons.push(7);
        let title = title_after(&mut t, &semicolons);
        assert!(title.len() <= MAX_TITLE_BYTES);
        assert_ne!(title, "");
        assert!("a;".repeat(1000).starts_with(&title));
    }

    #[test]
    fn a_title_cut_by_the_osc_limit_keeps_its_whole_characters() {
        let mut t = term(20, 4, b"");
        let mut cut = vec![b'a'; OSC_LIMIT - b"2".len() - 1];
        cut.extend("é".as_bytes());
        let kept = "a".repeat((OSC_LIMIT - 2).min(MAX_TITLE_BYTES));
        assert_eq!(title_after(&mut t, &set_title(&cut)), kept);
        assert_eq!(title_after(&mut t, b"\x1b]2;new\xc3\x07"), kept);
        assert_eq!(title_after(&mut t, b"\x1b]2;new\xc3\x1b\\"), kept);

        let mut whole = vec![b'a'; MAX_TITLE_BYTES - 2];
        whole.extend("é".as_bytes());
        let title = String::from_utf8(whole.clone()).unwrap();
        assert_eq!(title_after(&mut t, &set_title(&whole)), title);
    }

    #[test]
    fn a_title_keeps_its_first_15_parts() {
        let mut t = term(20, 4, b"");
        let parts: Vec<String> = (1..=16).map(|n| n.to_string()).collect();
        let fifteen = parts[..15].join(";");
        let set = |text: &str| format!("\x1b]2;{text}\x07").into_bytes();
        assert_eq!(title_after(&mut t, &set(&fifteen)), fifteen);
        assert_eq!(title_after(&mut t, &set(&parts.join(";"))), fifteen);
    }

    #[test]
    fn a_reset_and_the_alternate_screen_keep_the_title() {
        let mut t = term(20, 4, b"");
        assert_eq!(title_after(&mut t, b"\x1b]2;t\x07"), "t");
        assert_eq!(title_after(&mut t, b"\x1bc"), "t");
        assert_eq!(title_after(&mut t, b"\x1b[?1049h"), "t");
        assert_eq!(title_after(&mut t, b"\x1b]2;alt\x07"), "alt");
        assert_eq!(title_after(&mut t, b"\x1b[?1049l"), "alt");
    }
}
