//! The colours of the host terminal, which it tells in answers mixed into what
//! is typed.
//!
//! An answer is `ESC ] 10 ;` or `ESC ] 11 ;`, a payload, and BEL or `ESC \`.
//! Whatever its payload says, it is never typed, and the terminal is not
//! trusted to end it.

use std::mem;
use std::time::{Duration, Instant};

use flummux_protocol::{ClientMessage, HostColors};

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;

/// What begins an answer that tells the foreground.
const FOREGROUND: &[u8] = b"\x1b]10;";
/// What begins an answer that tells the background.
const BACKGROUND: &[u8] = b"\x1b]11;";

/// The most bytes kept of an answer's payload. The longest that gives a colour
/// has 18.
const MAX_ANSWER: usize = 64;

/// How long after the last read an answer that has not ended is given up.
const ANSWER_IDLE: Duration = Duration::from_secs(5);

/// Which colour an answer tells.
#[derive(Clone, Copy)]
enum Told {
    Foreground,
    Background,
}

impl Told {
    /// Which colour the answer that `bytes` begin with tells, if they begin
    /// with one.
    fn begun_by(bytes: &[u8]) -> Option<Told> {
        if bytes.starts_with(FOREGROUND) {
            Some(Told::Foreground)
        } else if bytes.starts_with(BACKGROUND) {
            Some(Told::Background)
        } else {
            None
        }
    }
}

/// An answer that has begun and not ended.
struct Answer {
    told: Told,
    /// The first [`MAX_ANSWER`] bytes of the payload read so far.
    payload: Vec<u8>,
}

impl Answer {
    fn new(told: Told) -> Answer {
        Answer {
            told,
            payload: Vec::new(),
        }
    }

    /// Adds `bytes` to the payload, as far as there is room.
    fn push(&mut self, bytes: &[u8]) {
        let room = MAX_ANSWER - self.payload.len();
        self.payload.extend(bytes.iter().take(room));
    }
}

/// Takes the terminal's answers to the colour query out of what is typed.
#[derive(Default)]
pub(crate) struct ColorAnswers {
    known: HostColors,
    open: Option<Answer>,
    /// The end of the last read, which goes in front of the next: an ESC that
    /// may end the answer.
    pending: Vec<u8>,
    /// The end of the last read, if it may begin an answer. It was typed.
    typed_start: Vec<u8>,
    last_read: Option<Instant>,
}

/// What one read came to.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Taken {
    /// Every colour known, if this read changed one.
    pub(crate) colors: Option<HostColors>,
    /// The bytes that were typed.
    pub(crate) input: Vec<u8>,
}

impl Taken {
    /// The colours first, then the input; nothing for a part that is empty.
    pub(crate) fn messages(self) -> Vec<ClientMessage> {
        let colors = self.colors.map(ClientMessage::HostColors);
        let input = (!self.input.is_empty()).then_some(ClientMessage::Input(self.input));
        colors.into_iter().chain(input).collect()
    }
}

impl ColorAnswers {
    /// Takes the answers out of `bytes`, read at `now`.
    pub(crate) fn take(&mut self, bytes: &[u8], now: Instant) -> Taken {
        let last_read = self.last_read.replace(now);
        if last_read.is_some_and(|last| now.duration_since(last) >= ANSWER_IDLE)
            && self.open.take().is_some()
        {
            self.pending.clear();
        }
        let known = self.known;
        let mut read = mem::take(&mut self.pending);
        read.extend_from_slice(bytes);
        let mut input = Vec::new();
        let mut rest = self.after_typed_start(&read);
        while !rest.is_empty() {
            rest = match self.open.take() {
                Some(answer) => self.answered(answer, rest),
                None => self.typed(rest, &mut input),
            };
        }
        Taken {
            colors: (self.known != known).then_some(self.known),
            input,
        }
    }

    /// Opens the answer whose start was typed at the end of the last read, if
    /// `read` begins with all the rest of that start. Returns what follows it.
    fn after_typed_start<'a>(&mut self, read: &'a [u8]) -> &'a [u8] {
        let start = mem::take(&mut self.typed_start);
        if start.is_empty() {
            return read;
        }
        let Some(told) = Told::begun_by(&[&start, read].concat()) else {
            return read;
        };
        self.open = Some(Answer::new(told));
        &read[FOREGROUND.len() - start.len()..]
    }

    /// Moves what was typed at the front of `rest`, up to the next answer or
    /// one more ESC, to `input`. Returns what follows it.
    fn typed<'a>(&mut self, rest: &'a [u8], input: &mut Vec<u8>) -> &'a [u8] {
        let plain = rest.iter().take_while(|&&byte| byte != ESC).count();
        let (typed, rest) = rest.split_at(plain);
        input.extend_from_slice(typed);
        if let Some(told) = Told::begun_by(rest) {
            self.open = Some(Answer::new(told));
            return &rest[FOREGROUND.len()..];
        }
        if FOREGROUND.starts_with(rest) || BACKGROUND.starts_with(rest) {
            input.extend_from_slice(rest);
            self.typed_start = rest.to_vec();
            return &[];
        }
        input.push(ESC);
        &rest[1..]
    }

    /// Reads `rest` as more of `answer`, which stays open if `rest` ends first.
    /// Returns what follows it.
    fn answered<'a>(&mut self, mut answer: Answer, rest: &'a [u8]) -> &'a [u8] {
        let printable = |byte: &&u8| matches!(byte, 0x20..=0x7e);
        let (payload, end) = rest.split_at(rest.iter().take_while(printable).count());
        answer.push(payload);
        match end {
            [] | [ESC] => {
                self.pending = end.to_vec();
                self.open = Some(answer);
                &[]
            }
            [BEL, after @ ..] | [ESC, b'\\', after @ ..] => {
                self.learn(&answer);
                after
            }
            broken_off => broken_off,
        }
    }

    /// Keeps the colour `answer` tells, if it tells one.
    fn learn(&mut self, answer: &Answer) {
        let Some(color) = parse(&answer.payload) else {
            return;
        };
        match answer.told {
            Told::Foreground => self.known.fg = Some(color),
            Told::Background => self.known.bg = Some(color),
        }
    }
}

/// The colour in an answer's payload: `rgb:` and three components of two
/// hexadecimal digits each, or of four each, of which the first two count.
fn parse(payload: &[u8]) -> Option<[u8; 3]> {
    let components: Vec<&[u8]> = payload
        .strip_prefix(b"rgb:")?
        .split(|&byte| byte == b'/')
        .collect();
    let &[r, g, b] = components.as_slice() else {
        return None;
    };
    let digits = r.len();
    if ![2, 4].contains(&digits) || g.len() != digits || b.len() != digits {
        return None;
    }
    Some([component(r)?, component(g)?, component(b)?])
}

/// The value of the first two of `digits`, if all are hexadecimal.
fn component(digits: &[u8]) -> Option<u8> {
    let digits = std::str::from_utf8(digits).ok()?;
    if !digits.bytes().all(|digit| digit.is_ascii_hexdigit()) {
        return None;
    }
    u8::from_str_radix(digits.get(..2)?, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FG: &[u8] = b"\x1b]10;rgb:1234/5678/9abc\x1b\\";
    const FG_KNOWN: HostColors = HostColors {
        fg: Some([0x12, 0x56, 0x9a]),
        bg: None,
    };

    /// What came of `reads`, taken by `answers` in turn at `now`: all that was
    /// typed, and the colours last told.
    fn taken_from(
        answers: &mut ColorAnswers,
        reads: &[&[u8]],
        now: Instant,
    ) -> (Vec<u8>, Option<HostColors>) {
        let mut input = Vec::new();
        let mut colors = None;
        for read in reads {
            let taken = answers.take(read, now);
            input.extend(taken.input);
            colors = taken.colors.or(colors);
        }
        (input, colors)
    }

    #[test]
    fn an_answer_is_taken_out_of_what_is_typed() {
        let read = [b"a", FG, b"b\x1b]11;rgb:AA/bb/0C\x07c"].concat();
        let taken = ColorAnswers::default().take(&read, Instant::now());
        let colors = HostColors {
            bg: Some([0xaa, 0xbb, 0x0c]),
            ..FG_KNOWN
        };
        assert_eq!(
            taken,
            Taken {
                colors: Some(colors),
                input: b"abc".to_vec()
            }
        );
    }

    /// What comes of `a`, [`FG`] and `b` when the first of two reads ends after
    /// `cut` bytes of the answer.
    fn cut_at(answers: &mut ColorAnswers, cut: usize) -> (Vec<u8>, Option<HostColors>) {
        let (start, rest) = FG.split_at(cut);
        let reads = [[b"a", start].concat(), [rest, b"b"].concat()];
        taken_from(
            answers,
            &reads.each_ref().map(Vec::as_slice),
            Instant::now(),
        )
    }

    #[test]
    fn an_answer_cut_after_its_start_is_never_typed() {
        for cut in 5..FG.len() {
            let cut_there = cut_at(&mut ColorAnswers::default(), cut);
            assert_eq!(cut_there, (b"ab".to_vec(), Some(FG_KNOWN)), "cut at {cut}");
        }
    }

    #[test]
    fn the_rest_of_an_answer_is_swallowed_though_its_start_was_typed() {
        for cut in 1..5 {
            let (input, colors) = cut_at(&mut ColorAnswers::default(), cut);
            assert_eq!(input, [b"a", &FG[..cut], b"b"].concat(), "cut at {cut}");
            assert_eq!(colors, Some(FG_KNOWN), "cut at {cut}");
        }
    }

    #[test]
    fn an_answer_with_no_colour_is_swallowed_and_changes_nothing() {
        let mut answers = ColorAnswers::default();
        let now = Instant::now();
        answers.take(FG, now);
        let long = format!("rgb:12/34/56{}", " ".repeat(10_000));
        for payload in [
            "",
            "?",
            "rgb:",
            "rgb:12/34",
            "rgb:1/2/3",
            "rgb:123/456/789",
            "rgb:12/34/5678",
            "rgb:12/34/zz",
            "rgb:12/34/56/78",
            "rgb:+1/22/33",
            "rgba:1212/3434/5656/ffff",
            "#123456",
            "red",
            &long,
        ] {
            let begun = format!("x\x1b]10;{payload}");
            let reads: [&[u8]; 2] = [begun.as_bytes(), b"\x07y"];
            assert_eq!(
                taken_from(&mut answers, &reads, now),
                (b"xy".to_vec(), None),
                "{payload:?}"
            );
        }
    }

    #[test]
    fn a_long_answer_is_kept_only_in_part() {
        let mut answers = ColorAnswers::default();
        let now = Instant::now();
        answers.take(b"\x1b]10;", now);
        for _ in 0..100 {
            answers.take(&[b' '; 1000], now);
        }
        let kept = answers.open.map(|answer| answer.payload.len());
        assert_eq!(kept, Some(MAX_ANSWER));
    }

    #[test]
    fn other_sequences_are_typed_as_they_are() {
        let now = Instant::now();
        for typed in [
            "\x1b",
            "\x1b[A",
            "\x1b]",
            "\x1b]1",
            "\x1b]12;rgb:11/22/33\x07",
            "\x1b]1;x\x07",
            "\x1b]110\x07",
            "\x1b\x1b[A",
            "\x02d",
            "\u{e9}\u{4e16}",
            "\x1b[200~]10;\x1b[201~",
        ] {
            let taken = ColorAnswers::default().take(typed.as_bytes(), now);
            assert_eq!(taken.input, typed.as_bytes(), "{typed:?}");
            assert_eq!(taken.colors, None, "{typed:?}");
        }
        let mut answers = ColorAnswers::default();
        assert_eq!(answers.take(b"\x1b", now).input, b"\x1b");
        assert_eq!(answers.take(b"[A", now).input, b"[A");
        assert_eq!(answers.take(b"]10;", now).input, b"]10;");
    }

    #[test]
    fn an_answer_that_never_ends_gives_typing_back() {
        let begun = b"\x1b]10;rgb:12";
        for (first, wait, then, typed) in [
            (&begun[..], 1, &b"ls\r"[..], &b"\r"[..]),
            (begun, 1, b"\x1b[A", b"\x1b[A"),
            (b"\x1b]10;rgb:12\x1b", 1, b"[A", b"\x1b[A"),
            (b"\x1b]10;rgb:12\x1b", 5, b"ls", b"ls"),
            (begun, 5, b"ls", b"ls"),
            (begun, 1, "\u{e9}".as_bytes(), "\u{e9}".as_bytes()),
        ] {
            let mut answers = ColorAnswers::default();
            let start = Instant::now();
            assert_eq!(answers.take(first, start).input, b"");
            let later = start + Duration::from_secs(wait);
            assert_eq!(answers.take(then, later).input, typed, "{then:?}");
            assert_eq!(answers.take(b"ls", later).input, b"ls", "{then:?}");
        }
        let restarted = [&begun[..], FG].concat();
        let taken = ColorAnswers::default().take(&restarted, Instant::now());
        assert_eq!(
            taken,
            Taken {
                colors: Some(FG_KNOWN),
                input: Vec::new()
            }
        );
    }

    #[test]
    fn a_colour_told_again_is_no_change() {
        let mut answers = ColorAnswers::default();
        let now = Instant::now();
        assert_eq!(answers.take(FG, now).colors, Some(FG_KNOWN));
        assert_eq!(answers.take(FG, now), Taken::default());
    }
}
