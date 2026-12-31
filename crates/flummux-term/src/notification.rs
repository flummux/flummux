//! The desktop notifications a program asks for with OSC 9, OSC 99 and
//! OSC 777.
//!
//! The rules follow the terminals that define the sequences, kitty and foot:
//!
//! - `OSC 9 ; TEXT` is a notification without a title. If the text up to its
//!   first `;` or its end is a whole number, it is a command of `ConEmu`, such
//!   as a progress report (`9;4`), and ignored.
//! - `OSC 777 ; notify ; TITLE ; TEXT` is one with a title, which ends at the
//!   first `;`. The text may be missing. Any other command than `notify` is
//!   ignored.
//! - `OSC 99 ; METADATA ; PAYLOAD` is a part of one. The metadata are
//!   `key=value` pairs separated by `:`, of which the id (`i`), `d=0` (more
//!   parts follow), `e=1` (the payload is base64) and `p` (what the payload
//!   is: `title`, the default, or `body`) are read. Parts with the same id
//!   are joined in order until one does not say `d=0`. Base64 may be encoded
//!   per part or cut anywhere after encoding.
//! - In an OSC 99, a query (`p=?`, `p=alive`) and `p=close` do nothing and are
//!   never answered. A part of any other kind adds no text.
//! - Text that is not UTF-8 and a part that is not base64 drop the
//!   notification they belong to.
//! - One OSC 99 notification at a time is held unfinished. Another that is
//!   unfinished too replaces it; one that is whole leaves it alone.
//! - The parser keeps at most 16 OSC parameters, so a text with that many `;`
//!   loses its end. A title and a text are at most [`MAX_TITLE_BYTES`] bytes
//!   each, cut at a character boundary.

use crate::clipboard;
use crate::terminal::{Emulator, filled};
use crate::title::{MAX_TITLE_BYTES, bounded};

/// How many finished notifications wait to be taken. Past that, new ones are
/// dropped.
pub(crate) const MAX_WAITING: usize = 8;

/// The longest id of an OSC 99 notification, in bytes.
const MAX_ID: usize = 256;

/// Acts on one OSC string, already split at `;`, when it is a notification.
pub(crate) fn osc(emu: &mut Emulator, params: &[&[u8]]) {
    let finished = match params {
        [b"9", text @ ..] => conemu(text, filled(params)),
        [b"777", b"notify", title, text @ ..] => {
            let cut = filled(params);
            bounded(title.to_vec(), cut).zip(bounded(text.join(&b';'), cut))
        }
        [b"99", metadata, payload @ ..] if !payload.is_empty() => {
            kitty(emu, metadata, &payload.join(&b';'))
        }
        _ => None,
    };
    if let Some(finished) = finished
        && emu.notifications.len() < MAX_WAITING
    {
        emu.notifications.push(finished);
    }
}

/// The notification of an OSC 9 whose text is `text`, split at `;`.
fn conemu(text: &[&[u8]], cut: bool) -> Option<(String, String)> {
    let first = text.first()?;
    if !first.is_empty() && first.iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some((String::new(), bounded(text.join(&b';'), cut)?))
}

/// The notification that the OSC 99 part of `metadata` and `payload`
/// completes. A part that completes none is held, if more are to come.
fn kitty(emu: &mut Emulator, metadata: &[u8], payload: &[u8]) -> Option<(String, String)> {
    let part = Part::read(metadata);
    if matches!(part.kind, b"?" | b"alive" | b"close") || part.id.len() > MAX_ID {
        return None;
    }
    let mut whole = emu
        .unfinished
        .take_if(|held| held.id == part.id)
        .unwrap_or_else(|| Unfinished {
            id: part.id.to_vec(),
            ..Unfinished::default()
        });
    match part.kind {
        b"title" => whole.title.add(payload, part.base64)?,
        b"body" => whole.text.add(payload, part.base64)?,
        _ => {}
    }
    if part.more {
        emu.unfinished = Some(whole);
        return None;
    }
    whole.finish()
}

/// What the metadata of an OSC 99 say of its payload.
struct Part<'a> {
    id: &'a [u8],
    kind: &'a [u8],
    more: bool,
    base64: bool,
}

impl<'a> Part<'a> {
    fn read(metadata: &'a [u8]) -> Part<'a> {
        let mut part = Part {
            id: b"",
            kind: b"title",
            more: false,
            base64: false,
        };
        for pair in metadata.split(|&byte| byte == b':') {
            match pair {
                [b'i', b'=', id @ ..] => part.id = id,
                [b'p', b'=', kind @ ..] => part.kind = kind,
                [b'd', b'=', done @ ..] => part.more = done == b"0",
                [b'e', b'=', encoding @ ..] => part.base64 = encoding == b"1",
                _ => {}
            }
        }
        part
    }
}

/// The OSC 99 notification whose last part has not come.
#[derive(Default)]
pub(crate) struct Unfinished {
    id: Vec<u8>,
    title: Field,
    text: Field,
}

impl Unfinished {
    /// The most bytes one holds: an id, a title, a text, and 3 base64 digits
    /// for each of the last two.
    pub(crate) const MAX_BYTES: usize = MAX_ID + 2 * (MAX_TITLE_BYTES + 3);

    /// How many bytes it holds.
    pub(crate) fn bytes(&self) -> usize {
        self.id.len() + self.title.held() + self.text.held()
    }

    /// Its title and text, or `None` if one of them cannot be read.
    fn finish(self) -> Option<(String, String)> {
        self.title.finish().zip(self.text.finish())
    }
}

/// What has come of a title or a text.
#[derive(Default)]
struct Field {
    /// At most [`MAX_TITLE_BYTES`] bytes.
    bytes: Vec<u8>,
    /// The base64 digits at the end that make no whole group of 4 yet.
    digits: Vec<u8>,
    /// Whether some bytes were not kept.
    cut: bool,
}

impl Field {
    /// How many bytes it holds, base64 digits included.
    fn held(&self) -> usize {
        self.bytes.len() + self.digits.len()
    }

    /// Adds `payload` to its end, or `None` if that, or what is held of the
    /// part before it, is not base64 and should be. Before a plain part and
    /// at the end, digits held once bytes were cut are ignored: the parser may
    /// have cut their group too.
    fn add(&mut self, payload: &[u8], base64: bool) -> Option<()> {
        let held = std::mem::take(&mut self.digits);
        if base64 {
            let digits = [&held, payload].concat();
            let (groups, rest) = digits.split_at(digits.len() / 4 * 4);
            if groups.ends_with(b"=") && !rest.is_empty() {
                return None;
            }
            self.keep(&clipboard::base64(groups)?);
            self.digits = rest.to_vec();
        } else {
            if !self.cut {
                self.keep(&clipboard::base64(&held)?);
            }
            self.keep(payload);
        }
        Some(())
    }

    /// Adds what fits of `bytes`.
    fn keep(&mut self, bytes: &[u8]) {
        let fits = bytes.len().min(MAX_TITLE_BYTES - self.bytes.len());
        self.bytes.extend_from_slice(&bytes[..fits]);
        self.cut |= fits < bytes.len();
    }

    /// Its text, or `None` if it is not base64 that should be, or not UTF-8.
    fn finish(mut self) -> Option<String> {
        self.add(b"", false)?;
        bounded(self.bytes, self.cut)
    }
}

#[cfg(test)]
mod tests {
    use crate::Terminal;
    use crate::testing::{term, text};

    const NONE: [&str; 0] = [];

    /// The notifications `t` has waiting, each as `title|text`.
    fn take(t: &mut Terminal) -> Vec<String> {
        let taken = t.take_notifications().into_iter();
        taken
            .map(|(title, text)| format!("{title}|{text}"))
            .collect()
    }

    /// What a program that prints `printed` leaves, as [`take`] gives it.
    fn taken_from(printed: &[u8]) -> Vec<String> {
        take(&mut term(10, 2, printed))
    }

    /// What a program that prints `oscs`, each an OSC string without its
    /// start and end, leaves, as [`take`] gives it.
    fn taken(oscs: &[&str]) -> Vec<String> {
        let printed: String = oscs.iter().flat_map(|osc| ["\x1b]", osc, "\x07"]).collect();
        taken_from(printed.as_bytes())
    }

    #[test]
    fn osc_9_is_a_text_unless_it_is_a_number() {
        for (osc, text) in [
            ("9;hi", "hi"),
            ("9;a;b", "a;b"),
            ("9;5 tests failed", "5 tests failed"),
            ("9;;x", ";x"),
        ] {
            assert_eq!(taken(&[osc]), [format!("|{text}")], "{osc}");
        }
        for osc in ["9", "9;4", "9;4;1;50", "9;9;/tmp", "9;12", "9;100;x"] {
            assert_eq!(taken(&[osc]), NONE, "{osc}");
        }
    }

    #[test]
    fn osc_777_is_split_at_the_first_semicolon() {
        for (osc, text) in [
            ("777;notify;t;b", "b"),
            ("777;notify;t;b;c", "b;c"),
            ("777;notify;t", ""),
        ] {
            assert_eq!(taken(&[osc]), [format!("t|{text}")], "{osc}");
        }
        for osc in ["777", "777;notify", "777;preexec;x"] {
            assert_eq!(taken(&[osc]), NONE, "{osc}");
        }
    }

    #[test]
    fn osc_99_parts_are_joined_by_id() {
        let cases: [(&[&str], &str); 6] = [
            (&["99;;hi"], "hi|"),
            (&["99;;a;b"], "a;b|"),
            (
                &["99;i=1:d=0;Ti", "99;i=1:d=0;tle", "99;i=1:p=body;text"],
                "Title|text",
            ),
            (&["99;d=0;T", "99;p=body;b"], "T|b"),
            (
                &["99;i=1:d=0;T", "99;i=1:p=body:d=0;b", "99;i=1:d=1;"],
                "T|b",
            ),
            (&["99;p=body:x=y:u=2:o=unfocused;b"], "|b"),
        ];
        for (oscs, want) in cases {
            assert_eq!(taken(oscs), [want], "{oscs:?}");
        }
        for osc in ["99", "99;i=1", "99;i=1:d=0;T"] {
            assert_eq!(taken(&[osc]), NONE, "{osc}");
        }
    }

    #[test]
    fn queries_icons_and_buttons_are_no_text() {
        let mut t = term(10, 2, b"\x1b]99;i=1:d=0;T\x07");
        for payload in ["?", "alive", "close"] {
            let replies = t.feed(format!("\x1b]99;i=1:p={payload};\x07").as_bytes());
            assert_eq!(replies, b"", "{payload}");
            assert_eq!(take(&mut t), NONE, "{payload}");
        }
        t.feed(b"\x1b]99;i=1:p=body;b\x07");
        assert_eq!(take(&mut t), ["T|b"]);

        let icon = taken(&["99;i=1:d=0;T", "99;i=1:p=icon:e=1;####"]);
        assert_eq!(icon, ["T|"]);
    }

    #[test]
    fn base64_may_be_cut_anywhere() {
        for at in 0..=8 {
            let (start, end) = "w6nigqx4".split_at(at);
            let parts = [
                format!("99;i=1:e=1:d=0;{start}"),
                format!("99;i=1:e=1;{end}"),
            ];
            let parts = parts.each_ref().map(String::as_str);
            assert_eq!(taken(&parts), ["é€x|"], "{at}");
        }
        for (oscs, want) in [
            (&["99;i=1:e=1:d=0;YQ==", "99;i=1:e=1;Yg=="][..], "ab|"),
            (&["99;e=1;YWI"], "ab|"),
            (&["99;i=1:e=1:d=0;YWI", "99;i=1;c"], "abc|"),
        ] {
            assert_eq!(taken(oscs), [want], "{oscs:?}");
        }
        let broken = ["99;i=1:d=0;T", "99;i=1:e=1:p=body;$$$$"];
        assert_eq!(taken(&broken), NONE);
        let after = taken(&[broken[0], broken[1], "99;i=1;new"]);
        assert_eq!(after, ["new|"]);
    }

    #[test]
    fn base64_that_goes_on_after_its_padding_is_dropped() {
        for oscs in [
            &["99;e=1;YQ==YQ"][..],
            &["99;e=1;YWI=YQ"],
            &["99;i=1:e=1:d=0;YQ=", "99;i=1:e=1;=YQ"],
        ] {
            assert_eq!(taken(oscs), NONE, "{oscs:?}");
        }
    }

    #[test]
    fn an_unfinished_notification_meets_other_ids() {
        let whole = taken(&["99;i=1:d=0;one", "99;i=2;two", "99;i=1:p=body;b"]);
        assert_eq!(whole, ["two|", "one|b"]);
        let parted = taken(&["99;i=1:d=0;one", "99;i=2:d=0;two", "99;i=1:p=body;b"]);
        assert_eq!(parted, ["|b"]);
    }

    #[test]
    fn what_is_held_is_bounded() {
        let half = "a".repeat(1000);
        let most = "a".repeat(1024);
        let parts = ["title:d=0", "title:d=0", "body:d=0", "body"]
            .map(|kind| format!("99;i=1:p={kind};{half}"));
        let parts = parts.each_ref().map(String::as_str);
        assert_eq!(taken(&parts), [format!("{most}|{most}")]);

        let shorter = "a".repeat(1023);
        let split = format!("{shorter}é");
        assert_eq!(taken(&[&format!("9;{split}")]), [format!("|{shorter}")]);
        assert_eq!(taken(&[&format!("99;;{split}")]), [format!("{shorter}|")]);

        let long = "YWFh".repeat(20_000);
        for id in ["i", "ii", "iii", "iiii"] {
            let osc = format!("99;i={id}:e=1;{long}");
            assert_eq!(taken(&[&osc]), [format!("{most}|")], "{id}");
        }

        let id = "i".repeat(256);
        assert_eq!(taken(&[&format!("99;i={id};t")]), ["t|"]);
        assert_eq!(taken(&[&format!("99;i={id}i;t")]), NONE);

        let many: Vec<String> = (0..10).map(|n| format!("9;{n}x")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let first: Vec<_> = (0..8).map(|n| format!("|{n}x")).collect();
        assert_eq!(taken(&many), first);
    }

    #[test]
    fn text_that_is_not_utf8_is_dropped() {
        for start in ["9;", "777;notify;", "777;notify;t;", "99;;"] {
            let printed = [b"\x1b]", start.as_bytes(), b"a\xffb\x07"].concat();
            assert_eq!(taken_from(&printed), NONE, "{start}");
        }
    }

    #[test]
    fn a_reset_drops_the_unfinished_one_alone() {
        let printed = b"\x1b]9;a\x07\x1b]99;i=1:d=0;T\x07\x1bc\x1b]99;i=1:p=body;b\x07";
        assert_eq!(taken_from(printed), ["|a", "|b"]);
    }

    #[test]
    fn a_sequence_may_be_cut_anywhere_and_draws_nothing() {
        let printed = b"\x1b]777;notify;t;\xc3\xa9\x1b\\x";
        for at in 0..=printed.len() {
            let (start, end) = printed.split_at(at);
            let mut t = term(10, 2, start);
            t.feed(end);
            assert_eq!(take(&mut t), ["t|é"], "{at}");
            assert_eq!(text(&t, 0), "x", "{at}");
        }
    }
}
