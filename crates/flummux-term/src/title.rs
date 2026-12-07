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

use crate::terminal::{Emulator, OSC_LIMIT};

/// The most bytes a title keeps.
pub const MAX_TITLE_BYTES: usize = 1024;

/// Acts on one OSC string, already split at `;`, when it sets the title.
pub(crate) fn osc(emu: &mut Emulator, params: &[&[u8]]) {
    if !matches!(params.first(), Some(&(b"0" | b"2"))) {
        return;
    }
    let kept: usize = params.iter().map(|param| param.len()).sum();
    let text = params[1..].join(&b';');
    let mut title = match String::from_utf8(text) {
        Ok(title) => title,
        Err(e) if kept == OSC_LIMIT && e.utf8_error().error_len().is_none() => e
            .as_bytes()
            .utf8_chunks()
            .next()
            .map_or_else(String::new, |chunk| chunk.valid().to_owned()),
        Err(_) => return,
    };
    let mut end = title.len().min(MAX_TITLE_BYTES);
    while !title.is_char_boundary(end) {
        end -= 1;
    }
    title.truncate(end);
    emu.title = title;
}

#[cfg(test)]
mod tests {
    use super::MAX_TITLE_BYTES;
    use crate::{Config, Size, Terminal};

    fn terminal() -> Terminal {
        Terminal::new(Size::new(20, 4), Config { history: 10 })
    }

    fn title_after(t: &mut Terminal, bytes: &[u8]) -> String {
        t.feed(bytes);
        t.title().to_owned()
    }

    #[test]
    fn osc_0_and_2_set_the_title() {
        let mut t = terminal();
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

    #[test]
    fn a_hostile_title_is_bounded_or_ignored() {
        let mut t = terminal();
        assert_eq!(title_after(&mut t, b"\x1b]2;ok\x07"), "ok");
        assert_eq!(title_after(&mut t, b"\x1b]2;a\xffb\x07"), "ok");

        let mut long = b"\x1b]2;".to_vec();
        long.extend(std::iter::repeat_n(b'a', 2000));
        long.push(7);
        assert_eq!(title_after(&mut t, &long), "a".repeat(1023));

        let mut cut = b"\x1b]2;".to_vec();
        cut.extend(std::iter::repeat_n(b'a', 1022));
        cut.extend("é".as_bytes());
        cut.push(7);
        assert_eq!(title_after(&mut t, &cut), "a".repeat(1022));
        assert_eq!(title_after(&mut t, b"\x1b]2;new\xc3\x07"), "a".repeat(1022));
        assert_eq!(
            title_after(&mut t, b"\x1b]2;new\xc3\x1b\\"),
            "a".repeat(1022)
        );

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
    fn a_title_keeps_its_first_15_parts() {
        let mut t = terminal();
        let parts: Vec<String> = (1..=16).map(|n| n.to_string()).collect();
        let fifteen = parts[..15].join(";");
        let set = |text: &str| format!("\x1b]2;{text}\x07").into_bytes();
        assert_eq!(title_after(&mut t, &set(&fifteen)), fifteen);
        assert_eq!(title_after(&mut t, &set(&parts.join(";"))), fifteen);
    }

    #[test]
    fn a_reset_and_the_alternate_screen_keep_the_title() {
        let mut t = terminal();
        assert_eq!(title_after(&mut t, b"\x1b]2;t\x07"), "t");
        assert_eq!(title_after(&mut t, b"\x1bc"), "t");
        assert_eq!(title_after(&mut t, b"\x1b[?1049h"), "t");
        assert_eq!(title_after(&mut t, b"\x1b]2;alt\x07"), "alt");
        assert_eq!(title_after(&mut t, b"\x1b[?1049l"), "alt");
    }
}
