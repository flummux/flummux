//! The line of text a floating box takes, and the keys that edit it.
//!
//! Only what renaming and a search need: a character is appended, Backspace
//! removes the last one, `C-u` clears the line, Enter answers and Escape, `C-c` and `C-g`
//! cancel. There is no cursor to move and no history; a general prompt would
//! add them. Whatever a terminal sends that is not text (escape sequences,
//! control characters, invalid UTF-8) is ignored.

use flummux_protocol::MAX_ZEROWIDTH;

use crate::model::is_hidden;
use crate::render::{clusters, text_width};

const ESC: char = '\x1b';
const BACKSPACE: char = '\x08';
const DELETE: char = '\x7f';
const CLEAR_LINE: char = '\x15';
const INTERRUPT: char = '\x03';
const BELL: char = '\x07';

/// What typing did to a line of text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Typed {
    /// The text changed.
    Changed,
    /// The text is as it was.
    Unchanged,
    /// Enter answered; what was typed after it was ignored.
    Entered,
    /// Escape, `C-c` or `C-g` cancelled; what was typed after it was
    /// ignored.
    Cancelled,
}

/// Which characters a line takes; typing any other adds nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Takes {
    /// Every character that is not [`is_hidden`], as a name may hold.
    Visible,
    /// Every character that is not a control character, as a copy's text
    /// may hold: a search looks for zero-width characters too.
    Text,
    /// Every character that is not [`is_hidden`], but for a combining mark
    /// that no cell would show: one with nothing before it, or after as many
    /// as a cell holds.
    Shown,
}

impl Takes {
    /// Whether `c` may follow a text that ends in the characters `last`,
    /// which share a cell.
    fn takes(self, c: char, last: &str) -> bool {
        match self {
            Takes::Visible => !is_hidden(c),
            Takes::Text => !c.is_control(),
            Takes::Shown => !is_hidden(c) && (!is_mark(c) || has_room_for_mark(last)),
        }
    }
}

/// Whether `c` takes no column of its own.
fn is_mark(c: char) -> bool {
    text_width(c.encode_utf8(&mut [0; 4])) == 0
}

/// Whether the cell that `last` share shows one more mark. The further
/// characters of an emoji take the room of marks.
fn has_room_for_mark(last: &str) -> bool {
    (1..=MAX_ZEROWIDTH).contains(&last.chars().count())
}

/// Where the characters that share the last cell of `text` start.
fn last_cell(text: &str) -> usize {
    let last = clusters(text).last();
    text.len() - last.map_or(0, |last| last.text.len())
}

/// The line of text a box takes, at most `max_bytes` bytes: with no hidden
/// character, or for a search with no control character.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LineEntry {
    text: String,
    /// The [`last_cell`] of the text.
    last_cell: usize,
    max_bytes: usize,
    takes: Takes,
}

/// One unit of typed bytes: a character, or bytes that are not UTF-8.
#[derive(Clone, Copy)]
enum Piece {
    Char(char),
    Invalid,
}

fn pieces(bytes: &[u8]) -> impl Iterator<Item = Piece> {
    bytes.utf8_chunks().flat_map(|chunk| {
        let valid = chunk.valid().chars().map(Piece::Char);
        valid.chain((!chunk.invalid().is_empty()).then_some(Piece::Invalid))
    })
}

impl LineEntry {
    /// `text`'s characters that are not hidden, while they fit `max_bytes`.
    pub(crate) fn new(text: &str, max_bytes: usize) -> LineEntry {
        let mut entry = LineEntry {
            text: String::new(),
            last_cell: 0,
            max_bytes,
            takes: Takes::Visible,
        };
        entry.add(text);
        entry
    }

    /// An empty line for the text of a search, at most `max_bytes` bytes,
    /// that takes every character a copy's text may hold, hidden ones
    /// included: a box shows those marked.
    pub(crate) fn for_search(max_bytes: usize) -> LineEntry {
        LineEntry {
            text: String::new(),
            last_cell: 0,
            max_bytes,
            takes: Takes::Text,
        }
    }

    /// An empty line for the answer to a question, at most `max_bytes` bytes,
    /// that takes only what its box shows: the person sees all they send.
    pub(super) fn for_answer(max_bytes: usize) -> LineEntry {
        LineEntry {
            text: String::new(),
            last_cell: 0,
            max_bytes,
            takes: Takes::Shown,
        }
    }

    /// The text so far.
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    /// Adds the characters of `text` it takes, as text and not as keys, while
    /// they fit its bound, and says whether there were any.
    pub(super) fn add(&mut self, text: &str) -> bool {
        let before = self.text.len();
        for c in text.chars() {
            if self.takes(c) && !self.append(c) {
                break;
            }
        }
        self.text.len() > before
    }

    /// Applies `bytes` as typed keys, stopping at an Enter or a cancel.
    pub(crate) fn type_bytes(&mut self, bytes: &[u8]) -> Typed {
        let before = self.text.clone();
        let mut pieces = pieces(bytes);
        while let Some(piece) = pieces.next() {
            let Piece::Char(c) = piece else {
                continue;
            };
            match c {
                '\r' | '\n' => return Typed::Entered,
                INTERRUPT | BELL => return Typed::Cancelled,
                ESC => match pieces.next() {
                    None => return Typed::Cancelled,
                    Some(Piece::Char('[')) => skip_control_sequence(&mut pieces),
                    Some(Piece::Char('O')) => {
                        pieces.next();
                    }
                    Some(_) => {}
                },
                BACKSPACE | DELETE => {
                    self.text.pop();
                    self.last_cell = last_cell(&self.text);
                }
                CLEAR_LINE => {
                    self.text.clear();
                    self.last_cell = 0;
                }
                c if self.takes(c) => {
                    self.append(c);
                }
                _ => {}
            }
        }
        if self.text == before {
            Typed::Unchanged
        } else {
            Typed::Changed
        }
    }

    /// Whether `c` may follow the text.
    fn takes(&self, c: char) -> bool {
        self.takes.takes(c, &self.text[self.last_cell..])
    }

    /// Adds `c` if the text stays within its bound.
    fn append(&mut self, c: char) -> bool {
        let fits = self.text.len() + c.len_utf8() <= self.max_bytes;
        if fits {
            self.text.push(c);
            self.last_cell += last_cell(&self.text[self.last_cell..]);
        }
        fits
    }
}

/// Skips what follows `ESC [`: up to and including its final character.
fn skip_control_sequence(pieces: &mut impl Iterator<Item = Piece>) {
    for piece in pieces {
        if matches!(piece, Piece::Char('@'..='~')) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_edits_the_line() {
        let mut e = LineEntry::new("sh", 64);
        assert_eq!(e.type_bytes(b"ell"), Typed::Changed);
        assert_eq!(e.text(), "shell");
        assert_eq!(e.type_bytes(b"\x7f\x08"), Typed::Changed);
        assert_eq!(e.text(), "she");
        assert_eq!(e.type_bytes(b"\x15"), Typed::Changed);
        assert_eq!(e.text(), "");
        assert_eq!(e.type_bytes(b"\x7f"), Typed::Unchanged);
        assert_eq!(e.type_bytes("é🙂".as_bytes()), Typed::Changed);
        assert_eq!(e.text(), "é🙂");
    }

    #[test]
    fn typing_handles_bursts_sequences_and_bad_bytes() {
        let mut e = LineEntry::new("", 64);
        assert_eq!(e.type_bytes(b"ab\x1b[A\x1bOP\x1bxc\r junk"), Typed::Entered);
        assert_eq!(e.text(), "abc");
        let mut e = LineEntry::new("", 64);
        assert_eq!(e.type_bytes(b"a\xffb\xc3"), Typed::Changed);
        assert_eq!(e.text(), "ab");
        assert_eq!(e.type_bytes(b"\t\x01\x00\xe2\x80\xae"), Typed::Unchanged);
        for cancel in [&b"\x1b"[..], b"\x03", b"\x07"] {
            assert_eq!(
                LineEntry::new("x", 64).type_bytes(cancel),
                Typed::Cancelled,
                "{cancel:?}"
            );
        }
        assert_eq!(LineEntry::new("x", 64).type_bytes(b"\n"), Typed::Entered);
    }

    #[test]
    fn the_line_never_passes_its_bound_or_holds_a_hidden_character() {
        let mut e = LineEntry::new(&"x".repeat(70), 64);
        assert_eq!(e.text(), "x".repeat(64));
        assert_eq!(e.type_bytes(b"y"), Typed::Unchanged);
        let mut e = LineEntry::new(&"x".repeat(63), 64);
        assert_eq!(e.type_bytes("é".as_bytes()), Typed::Unchanged);
        assert_eq!(LineEntry::new("a\u{200b}b\x1bc", 64).text(), "abc");
    }

    #[test]
    fn a_search_line_keeps_hidden_characters_but_not_controls() {
        let mut e = LineEntry::for_search(64);
        assert_eq!(
            e.type_bytes("a\u{200d}\u{202e}b\t\x01".as_bytes()),
            Typed::Changed
        );
        assert_eq!(e.text(), "a\u{200d}\u{202e}b");
        assert_eq!(
            LineEntry::new("", 64).type_bytes("\u{200d}".as_bytes()),
            Typed::Unchanged
        );
    }

    #[test]
    fn a_sequence_cut_short_or_broken_ends_the_read_without_a_cancel() {
        let mut e = LineEntry::new("", 64);
        assert_eq!(e.type_bytes(b"a\x1b[1;"), Typed::Changed);
        assert_eq!(e.type_bytes(b"b\x1b\xffc"), Typed::Changed);
        assert_eq!(e.text(), "abc");
    }
}
