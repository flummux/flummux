//! The name a program gives its window with `ESC k`.
//!
//! As in tmux and screen, `ESC k` starts a name string: the characters after
//! it up to BEL, CAN, SUB or the next escape (so `ESC \`) are the name, and
//! none of them is drawn. Any other C0 control inside the string is dropped.
//! At most [`MAX_TITLE_BYTES`] bytes are kept, cut at a character boundary.
//! The string is never drawn whatever the program's owner allows to be done
//! with it (X35: alacritty prints it). The latest finished one waits for
//! [`Terminal::take_window_name`](crate::Terminal::take_window_name).
//!
//! A string with no terminator hides what follows until the next escape
//! sequence, as in tmux.

use crate::terminal::Emulator;
use crate::title::MAX_TITLE_BYTES;

/// Ends a name string, like ESC.
const BEL: u8 = 0x07;
/// Ends a name string.
const CAN: u8 = 0x18;
/// Ends a name string.
const SUB: u8 = 0x1a;

/// A name string being collected.
#[derive(Default)]
pub(crate) struct NameString {
    text: String,
    /// A character did not fit: the string is cut there, and later characters
    /// are dropped too, so the name is a prefix of the string.
    full: bool,
}

impl NameString {
    /// How many bytes of the string are kept.
    pub(crate) fn bytes(&self) -> usize {
        self.text.len()
    }

    fn push(&mut self, c: char) {
        if self.full || self.text.len() + c.len_utf8() > MAX_TITLE_BYTES {
            self.full = true;
        } else {
            self.text.push(c);
        }
    }
}

/// Begins a name string.
pub(crate) fn start(emu: &mut Emulator) {
    emu.naming = Some(NameString::default());
}

/// Takes `c` for the open name string. False when none is open and `c` is
/// for the screen.
pub(crate) fn collect(emu: &mut Emulator, c: char) -> bool {
    let Some(name) = emu.naming.as_mut() else {
        return false;
    };
    name.push(c);
    true
}

/// Takes the C0 control `byte` for the open name string: BEL, CAN and SUB
/// end it and the others are dropped. False when none is open and `byte` is
/// for the screen.
pub(crate) fn control(emu: &mut Emulator, byte: u8) -> bool {
    if emu.naming.is_none() {
        return false;
    }
    if matches!(byte, BEL | CAN | SUB) {
        end(emu);
    }
    true
}

/// Finishes the open name string, if any: it is now the latest name.
pub(crate) fn end(emu: &mut Emulator) {
    if let Some(name) = emu.naming.take() {
        emu.window_name = Some(name.text);
    }
}

#[cfg(test)]
mod tests {
    use crate::testing::{CONFIG, text};
    use crate::{MAX_TITLE_BYTES, Size, Terminal};

    fn terminal() -> Terminal {
        Terminal::new(Size::new(20, 4), CONFIG)
    }

    #[test]
    fn esc_k_names_the_window_and_draws_nothing() {
        let mut t = terminal();
        t.feed(b"\x1bkbuild\x1b\\after");
        assert_eq!(t.take_window_name().as_deref(), Some("build"));
        assert_eq!(t.take_window_name(), None);
        assert_eq!(text(&t, 0), "after");
        t.feed(b"\x1bkone\x07\x1bktwo\x07");
        assert_eq!(t.take_window_name().as_deref(), Some("two"));
        t.feed(b"\x1bk\x1b\\");
        assert_eq!(t.take_window_name().as_deref(), Some(""));
        t.feed(b"\x1bka\nb\tc\x18");
        assert_eq!(t.take_window_name().as_deref(), Some("abc"));
        t.feed(b"\x1bkd\x1ae");
        assert_eq!(t.take_window_name().as_deref(), Some("d"));
        assert_eq!(text(&t, 0), "aftere");
    }

    #[test]
    fn a_name_string_leaves_rep_and_a_reset_alone() {
        let mut t = terminal();
        t.feed(b"a\x1bkzz\x07\x1b[3b");
        assert_eq!(text(&t, 0), "aaaa");
        t.feed(b"\x1bkkept\x1bc");
        assert_eq!(t.take_window_name().as_deref(), Some("kept"));
    }

    #[test]
    fn any_escape_ends_a_name_string_and_acts() {
        let mut t = terminal();
        t.feed(b"\x1bkhidden\x1b[2;1Hshown");
        assert_eq!(t.take_window_name().as_deref(), Some("hidden"));
        assert_eq!(text(&t, 1), "shown");
        t.feed(b"\x1bkx\x1b]2;title\x07");
        assert_eq!(
            (t.take_window_name().as_deref(), t.title()),
            (Some("x"), "title")
        );
        t.feed(b"\x1bky\x1bPq\x1b\\z");
        assert_eq!(t.take_window_name().as_deref(), Some("y"));
    }

    #[test]
    fn an_escape_sequence_the_parser_ignores_still_ends_a_name_string() {
        let mut t = terminal();
        t.feed(b"\x1bkfoo\x1b[1$2mbar\r\nmore");
        assert_eq!(t.take_window_name().as_deref(), Some("foo"));
        assert_eq!((text(&t, 0), text(&t, 1)), ("bar".into(), "more".into()));
        t.feed(b"\x1bkx\x1bXsos\x1b\\y");
        assert_eq!(t.take_window_name().as_deref(), Some("x"));
        assert_eq!(text(&t, 1), "morey");
    }

    #[test]
    fn a_name_string_ends_at_its_escape_wherever_the_input_is_cut() {
        let inputs: [&[u8]; 3] = [
            b"\x1bkfoo\x1b[1$2mbar",
            b"\x1b\rkfoo\x1b[1$2mbar",
            b"\x1b\x7f\x07kfoo\x1b[1$2mbar",
        ];
        for input in inputs {
            for at in 0..=input.len() {
                let mut t = terminal();
                t.feed(&input[..at]);
                t.feed(&input[at..]);
                let case = format!("{input:?} cut at {at}");
                assert_eq!(t.take_window_name().as_deref(), Some("foo"), "{case}");
                assert_eq!(text(&t, 0), "bar", "{case}");
            }
        }
    }

    #[test]
    fn a_name_string_is_bounded() {
        let mut t = terminal();
        let mut long = b"\x1bk".to_vec();
        long.extend(std::iter::repeat_n(b'a', 1_000_000));
        long.extend(b"\x1b\\");
        t.feed(&long);
        assert_eq!(t.take_window_name(), Some("a".repeat(MAX_TITLE_BYTES)));
        let mut cut = b"\x1bk".to_vec();
        cut.extend(std::iter::repeat_n(b'a', MAX_TITLE_BYTES - 1));
        cut.extend("é\x07".as_bytes());
        t.feed(&cut);
        assert_eq!(t.take_window_name(), Some("a".repeat(MAX_TITLE_BYTES - 1)));
        let mut later = b"\x1bk".to_vec();
        later.extend(std::iter::repeat_n(b'a', MAX_TITLE_BYTES - 1));
        later.extend("éb\x07".as_bytes());
        t.feed(&later);
        assert_eq!(
            t.take_window_name(),
            Some("a".repeat(MAX_TITLE_BYTES - 1)),
            "a name is a prefix of the string, not what fits around its gaps"
        );
    }

    #[test]
    fn a_name_string_survives_a_feed_cut_and_a_budget() {
        let mut t = terminal();
        t.feed(b"\x1bkab");
        t.feed(b"c\x1b\\");
        assert_eq!(t.take_window_name().as_deref(), Some("abc"));
        let input = b"\x1bkname\x07x";
        let mut rest = &input[..];
        while !rest.is_empty() {
            let fed = t.feed_within(rest, 1);
            assert!(fed.consumed > 0);
            rest = &rest[fed.consumed..];
        }
        assert_eq!(t.take_window_name().as_deref(), Some("name"));
        assert_eq!(text(&t, 0), "x");
    }
}
