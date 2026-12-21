//! Pane output as plain text: the bytes a program wrote, without the escape
//! sequences and control characters a terminal would act on.

const ESC: u8 = 0x1b;
const CAN: u8 = 0x18;
const SUB: u8 = 0x1a;
const BEL: u8 = 0x07;
const DEL: u8 = 0x7f;

/// Where the stripper is within the bytes it was fed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    /// Plain text.
    #[default]
    Ground,
    /// After ESC, before its final byte.
    Escape,
    /// In an escape sequence after an intermediate byte.
    Intermediate,
    /// In a control sequence, up to its final byte.
    Csi,
    /// In a string sequence (OSC, DCS, SOS, PM or APC), up to its terminator.
    /// Only an OSC also ends at BEL.
    Str { osc: bool },
    /// After ESC inside a string sequence.
    StrEscape,
}

/// Where the stripper puts the text it keeps.
trait Sink {
    /// Takes one character of text.
    fn put(&mut self, c: char);
}

impl Sink for String {
    fn put(&mut self, c: char) {
        self.push(c);
    }
}

/// A sink that keeps nothing.
struct Discard;

impl Sink for Discard {
    fn put(&mut self, _: char) {}
}

/// Strips bytes to plain text, one read at a time.
///
/// Where a read ends never changes the text: an unfinished sequence,
/// character or carriage return is carried to the next call. The work is
/// proportional to the bytes fed, and a string sequence's contents are not
/// kept.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Plain {
    mode: Mode,
    /// The start of a UTF-8 character the last read ended inside.
    held: Vec<u8>,
    /// The last byte was a carriage return (or a run of them), which already
    /// ended the line.
    after_cr: bool,
}

impl Plain {
    /// Appends the plain text of `bytes` to `out`.
    pub(crate) fn push(&mut self, bytes: &[u8], out: &mut String) {
        self.strip(bytes, out);
    }

    /// Strips `bytes` only to keep its place, keeping no text and
    /// allocating nothing.
    pub(crate) fn pass(&mut self, bytes: &[u8]) {
        self.strip(bytes, &mut Discard);
    }

    fn strip(&mut self, bytes: &[u8], out: &mut impl Sink) {
        for &byte in bytes {
            self.byte(byte, out);
        }
    }

    fn byte(&mut self, byte: u8, out: &mut impl Sink) {
        let after_cr = std::mem::take(&mut self.after_cr);
        if after_cr && byte == b'\r' {
            self.after_cr = true;
            return;
        }
        if after_cr && byte == b'\n' {
            return;
        }
        if byte == CAN || byte == SUB {
            self.flush_held(out);
            self.mode = Mode::Ground;
            return;
        }
        match self.mode {
            Mode::Ground => self.ground(byte, out),
            Mode::Escape | Mode::Intermediate => self.escape(byte, out),
            Mode::Csi => self.csi(byte, out),
            Mode::Str { osc } => self.string(byte, osc),
            Mode::StrEscape => {
                if byte == b'\\' {
                    self.mode = Mode::Ground;
                } else {
                    self.mode = Mode::Escape;
                    self.escape(byte, out);
                }
            }
        }
    }

    fn ground(&mut self, byte: u8, out: &mut impl Sink) {
        if !self.held.is_empty() {
            if byte & 0xc0 == 0x80 {
                self.held.push(byte);
                self.finish_held(out);
                return;
            }
            self.flush_held(out);
        }
        match byte {
            ESC => self.mode = Mode::Escape,
            0x00..=0x7f => self.control(byte, out),
            _ => {
                self.held.push(byte);
                self.finish_held(out);
            }
        }
    }

    /// A byte below 0x80 outside any sequence, or a control inside one.
    fn control(&mut self, byte: u8, out: &mut impl Sink) {
        match byte {
            b'\n' | b'\t' => out.put(char::from(byte)),
            b'\r' => {
                out.put('\n');
                self.after_cr = true;
            }
            0x00..=0x1f | DEL => {}
            _ => out.put(char::from(byte)),
        }
    }

    fn escape(&mut self, byte: u8, out: &mut impl Sink) {
        if self.interrupts(byte, out) {
            return;
        }
        match byte {
            0x20..=0x2f => self.mode = Mode::Intermediate,
            b'[' if self.mode == Mode::Escape => self.mode = Mode::Csi,
            b']' if self.mode == Mode::Escape => self.mode = Mode::Str { osc: true },
            b'P' | b'X' | b'^' | b'_' if self.mode == Mode::Escape => {
                self.mode = Mode::Str { osc: false };
            }
            0x30..=0x7e => self.mode = Mode::Ground,
            _ => {}
        }
    }

    fn csi(&mut self, byte: u8, out: &mut impl Sink) {
        if !self.interrupts(byte, out) && (0x40..=0x7e).contains(&byte) {
            self.mode = Mode::Ground;
        }
    }

    /// Acts on `byte` inside an escape or control sequence if it is one
    /// that every such sequence treats alike, and says whether it was: ESC
    /// begins a new sequence, a C0 control acts as it does in text, and a
    /// byte past 0x7f ends the sequence and is text.
    fn interrupts(&mut self, byte: u8, out: &mut impl Sink) -> bool {
        match byte {
            ESC => self.mode = Mode::Escape,
            0x00..=0x1f => self.control(byte, out),
            0x80..=0xff => {
                self.mode = Mode::Ground;
                self.ground(byte, out);
            }
            _ => return false,
        }
        true
    }

    fn string(&mut self, byte: u8, osc: bool) {
        match byte {
            ESC => self.mode = Mode::StrEscape,
            BEL if osc => self.mode = Mode::Ground,
            _ => {}
        }
    }

    /// Emits the held bytes once they make a whole character, or once they
    /// are known to be invalid.
    fn finish_held(&mut self, out: &mut impl Sink) {
        let wanted = match self.held[0] {
            0xc2..=0xdf => 2,
            0xe0..=0xef => 3,
            0xf0..=0xf4 => 4,
            _ => 1,
        };
        if wanted == 1 {
            self.flush_held(out);
        } else if self.held.len() == wanted {
            match std::str::from_utf8(&self.held) {
                Ok(text) => text
                    .chars()
                    .filter(|c| !('\u{80}'..='\u{9f}').contains(c))
                    .for_each(|c| out.put(c)),
                Err(_) => out.put(char::REPLACEMENT_CHARACTER),
            }
            self.held.clear();
        }
    }

    /// Emits a replacement character for held bytes that never completed.
    fn flush_held(&mut self, out: &mut impl Sink) {
        if !self.held.is_empty() {
            out.put(char::REPLACEMENT_CHARACTER);
            self.held.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Plain;

    fn plain(chunks: &[&[u8]]) -> String {
        let mut stripper = Plain::default();
        let mut out = String::new();
        for chunk in chunks {
            stripper.push(chunk, &mut out);
        }
        out
    }

    #[test]
    fn a_run_of_carriage_returns_before_a_newline_is_one_line_end() {
        assert_eq!(plain(&[b"a\r\r\nb"]), "a\nb");
        assert_eq!(plain(&[b"a\r", b"\r", b"\nb"]), "a\nb");
        assert_eq!(plain(&[b"a\r\r", b"\nb"]), "a\nb");
    }

    #[test]
    fn text_newlines_and_tabs_pass() {
        assert_eq!(plain(&[b"a\tb\nc"]), "a\tb\nc");
    }

    #[test]
    fn escape_sequences_are_dropped() {
        assert_eq!(plain(&[b"\x1b[1;31mok\x1b[0m"]), "ok");
        assert_eq!(plain(&[b"\x1b]2;title\x07x"]), "x");
        assert_eq!(plain(&[b"\x1b]8;;u\x1b\\y\x1b]8;;\x1b\\"]), "y");
        assert_eq!(plain(&[b"\x1bP1$r\x1b\\z"]), "z");
        assert_eq!(plain(&[b"\x1b_apc\x1b\\\x1b^pm\x1b\\\x1bXs\x1b\\w"]), "w");
        assert_eq!(plain(&[b"\x1b(0q\x1b7\x1b8\x1b=v"]), "qv");
    }

    #[test]
    fn controls_are_dropped_and_carriage_returns_end_lines() {
        assert_eq!(plain(&[b"a\x07b\x08c\x7fd\x00e"]), "abcde");
        assert_eq!(plain(&[b"1\r\n2\r3\r"]), "1\n2\n3\n");
        assert_eq!(plain(&["x\u{85}\u{9b}y".as_bytes()]), "xy");
    }

    #[test]
    fn split_sequences_and_characters_strip_alike() {
        let whole = b"\x1b[31m\xc3\xa9\x1b]0;t\x07\r\nok".as_slice();
        for at in 0..=whole.len() {
            let (a, b) = whole.split_at(at);
            assert_eq!(plain(&[a, b]), "\u{e9}\nok", "split at {at}");
        }
    }

    #[test]
    fn invalid_utf8_is_replaced_and_cancel_ends_a_sequence() {
        assert_eq!(plain(&[b"a\xffb"]), "a\u{fffd}b");
        assert_eq!(plain(&[b"\xe2\x82", b"x"]), "\u{fffd}x");
        assert_eq!(plain(&[b"\x1b[12\x18x", b"\x1b[3\x1ay"]), "xy");
        assert_eq!(plain(&[b"\x1b[1\x1b[2mz"]), "z");
    }

    #[test]
    fn an_escape_inside_a_string_that_does_not_end_it_starts_a_sequence() {
        assert_eq!(plain(&[b"\x1b]0;a\x1b[1;2mz"]), "z");
        assert_eq!(plain(&[b"\x1b]0;a\x1b[bz"]), "z");
        assert_eq!(plain(&[b"\x1bPq\x1bcz"]), "z");
        assert_eq!(plain(&[b"\x1b]0;a\x1b", b"\\z"]), "z");
    }

    #[test]
    fn a_byte_past_0x7f_in_a_control_sequence_ends_it_and_is_text() {
        assert_eq!(plain(&[b"\x1b[1\xc3\xa9x"]), "\u{e9}x");
        assert_eq!(plain(&[b"\x1b[1\xc3", b"\xa9x"]), "\u{e9}x");
        assert_eq!(plain(&[b"\x1b[1\xffx"]), "\u{fffd}x");
    }

    #[test]
    fn a_four_byte_character_split_across_reads_is_whole() {
        let smile = "\u{1f600}".as_bytes();
        for first in 1..smile.len() {
            for second in first..smile.len() {
                let chunks = [&smile[..first], &smile[first..second], &smile[second..]];
                assert_eq!(plain(&chunks), "\u{1f600}", "split at {first}, {second}");
            }
        }
    }

    #[test]
    fn a_carriage_return_ends_the_line_even_when_a_read_ends_after_it() {
        assert_eq!(plain(&[b"a\r", b"b"]), "a\nb");
        assert_eq!(plain(&[b"a\r", b"\x1b[0mb"]), "a\nb");
    }

    #[test]
    fn passing_bytes_keeps_the_place_and_no_text() {
        let mut stripper = Plain::default();
        let mut out = String::new();
        stripper.pass(b"a\x1b]0;ti");
        stripper.push(b"tle\x07ok", &mut out);
        assert_eq!(out, "ok");
        let mut stripper = Plain::default();
        let mut out = String::new();
        stripper.pass(b"x\r");
        stripper.push(b"\ny", &mut out);
        assert_eq!(out, "y");
    }
}
