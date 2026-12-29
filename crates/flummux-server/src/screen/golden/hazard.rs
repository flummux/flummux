//! Which feeds a composed stream may use: a feed is read for every input
//! that could reach a named divergence from whatever state the feeds
//! before it left, so the rule holds for corpus cases added later.
//! The divergences a composed stream reaches through state alone, with no
//! single feed to blame (X21, X23 at one row, X24, X51), are not read here:
//! the seeds that reach them are listed in `golden.rs` instead. X42 (a tab, or
//! a tab back, with a wrap pending or in the last column) is not read either,
//! although feeds of the cases `cbt`, `tbc`, `tab stops` and `tabs past the
//! last stop` reach it by themselves in a composed stream's 20 columns:
//! keeping them out would change every stream, so the seeds whose answer it
//! changes are listed there too. A BS or CUB with a wrap pending is X42 as
//! well, but no seed reaches it that way. X25 and X34 change only a reply, and
//! X28 (DECCOLM at one row) and X33 (SGR 21) no stream's final answer, so none
//! of them is read here. X36 (a cleared row ending the
//! line that wrapped onto it) is read only as ED 2 on the primary screen:
//! otherwise it shows only when the columns change, which composed resizes
//! never do. ED 0 is read where it may come at the top left of the primary
//! screen, which moves the screen into history (X41). X38 (a clear leaving out
//! the bottom rows that show nothing) and X39 (a pane that grows leaving the
//! cleared lines in history) are kept out by the rules for ED 2, that ED 0 and
//! RIS. X40 (RIS keeping the cursor's shape)
//! is not read either, since the dump leaves the cursor's style out.
//! X45 (a relative move stopping at a scroll margin) takes margins from one
//! feed and a move from another, so no single feed is to blame and it is not
//! read; no seed reaches it.
//! X47 (SGR 5 and 6 setting blink) is not read either: the one stream whose
//! final answer it changes, 34, already has no golden file (X42).
//! X48 (rows scrolled up in a region ending the line that wrapped below it)
//! is not read either: it shows only when the columns change, which composed
//! resizes never do, or when the oracle's ED 2 on the primary screen counts
//! the wrap mark, which no feed sends (X17).

use flummux_term::char_width;

/// The longest feed composed. An OSC string longer than flummux-term keeps
/// (64 KiB) is where it differs from the oracle the golden files were
/// written from (X6), and no feed this short can hold one. A feed that
/// leaves one open is kept out too, so no OSC spans feeds. DCS strings may:
/// neither emulator keeps their bytes.
const MAX_FEED: usize = 1024;

/// Why `bytes` is kept out of composed streams, or `None` if it may go in.
pub(super) fn hazard(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() > MAX_FEED {
        return Some("longer than an OSC may grow (X6)");
    }
    if leaves_osc_open(bytes) {
        return Some("an OSC left open, which later feeds could grow (X6)");
    }
    let text = String::from_utf8_lossy(bytes);
    if text.chars().any(|c| char_width(c) == 2) {
        return Some("a wide character (X9, X10, X29, X31)");
    }
    if text.contains(|c| matches!(c, '\u{200d}' | '\u{fe0f}' | '\u{1f1e6}'..='\u{1f1ff}')) {
        return Some("an emoji of several characters (X43)");
    }
    if bytes.contains(&0x0e) {
        return Some("SO, a shift DECSC does not save in the oracle (X12)");
    }
    escape_hazard(bytes).or_else(|| csi_hazard(bytes))
}

/// A hazard among the `ESC [` sequences, read in order so ED 0 and ED 2 are
/// known to fall on the alternate screen when the feed itself switched to it.
fn csi_hazard(bytes: &[u8]) -> Option<&'static str> {
    let mut alt = false;
    let mut before = None;
    for csi in csis(bytes) {
        if let Some(why) = csi.hazard(bytes.len(), alt) {
            return Some(why);
        }
        if !alt && csi.is_ed_0() && !past_column_one(bytes, before.as_ref(), csi.start) {
            return Some("ED 0 that may come at the top left of the primary screen (X41)");
        }
        if csi.private == Some(b'?') && csi.params.contains(&1049) {
            alt = csi.last == b'h';
        }
        before = Some(csi);
    }
    None
}

/// Whether the cursor is sure to be past column 1 at index `at` of a feed,
/// whatever state the feeds before it left. `before` is the last `ESC [`
/// sequence ahead of `at`. What comes straight before `at` must be text, or a
/// CUP to a column past the first: composed streams are 20 columns wide, so
/// text always leaves the cursor past column 1. This assumes that no feed
/// leaves the cursor at the top left inside an open DCS or `ESC k` name, where
/// text is not printed; no corpus feed does.
fn past_column_one(bytes: &[u8], before: Option<&Csi>, at: usize) -> bool {
    let between = &bytes[before.map_or(0, |csi| csi.end)..at];
    if between.is_empty() {
        before.is_some_and(Csi::is_cup_past_column_one)
    } else {
        between.iter().all(|b| matches!(b, b' '..=b'~'))
    }
}

/// Whether `bytes` ends inside an OSC string: after `ESC ]` with no BEL,
/// ESC, CAN or SUB since, any of which ends it.
fn leaves_osc_open(bytes: &[u8]) -> bool {
    let mut open = false;
    for (i, &b) in bytes.iter().enumerate() {
        if b == 0x1b && bytes.get(i + 1) == Some(&b']') {
            open = true;
        } else if open && matches!(b, 0x07 | 0x1b | 0x18 | 0x1a) {
            open = false;
        }
    }
    open
}

/// A hazard among the two-byte escapes: DECALN, and RIS unless ED 3 comes
/// straight after it and ends the feed, which drops the history RIS keeps
/// (X37) and the oracle's RIS dropped.
fn escape_hazard(bytes: &[u8]) -> Option<&'static str> {
    for (i, pair) in bytes.windows(2).enumerate() {
        match pair {
            [0x1b, b'c'] if &bytes[i + 2..] != b"\x1b[3J" => {
                return Some("RIS that leaves its history (X37), or bytes after it");
            }
            [0x1b, b'#'] if bytes.get(i + 2) == Some(&b'8') => {
                return Some("DECALN (X13)");
            }
            _ => {}
        }
    }
    None
}

/// A control sequence introduced by `ESC [`.
#[derive(Debug, PartialEq, Eq)]
struct Csi {
    /// The private marker (`<`, `=`, `>` or `?`), if any.
    private: Option<u8>,
    /// Each parameter's first part; an empty parameter counts as 0.
    params: Vec<u16>,
    /// Whether intermediate bytes come before the final byte.
    intermediate: bool,
    /// The final byte.
    last: u8,
    /// Where the sequence starts in the feed: the index of its ESC.
    start: usize,
    /// Where the sequence ends in the feed: the index after its final byte.
    end: usize,
}

impl Csi {
    /// The first parameter, 0 when there is none.
    fn first(&self) -> u16 {
        self.params.first().copied().unwrap_or(0)
    }

    /// Whether this is ED 0.
    fn is_ed_0(&self) -> bool {
        self.last == b'J' && self.first() == 0 && self.private.is_none() && !self.intermediate
    }

    /// Whether this is a CUP to a column past the first.
    fn is_cup_past_column_one(&self) -> bool {
        self.last == b'H'
            && self.params.get(1).is_some_and(|&col| col > 1)
            && self.private.is_none()
            && !self.intermediate
    }

    /// Why this sequence, in a feed of `len` bytes, is kept out of composed
    /// streams. `alt` says the feed has switched to the alternate screen.
    fn hazard(&self, len: usize, alt: bool) -> Option<&'static str> {
        let private_modes = |modes: &[u16]| {
            self.private == Some(b'?') && self.params.iter().any(|p| modes.contains(p))
        };
        if private_modes(&[2026]) {
            return Some("a synchronized update (X4)");
        }
        if private_modes(&[47, 1047]) {
            return Some("`?47` or `?1047` (X15)");
        }
        if private_modes(&[6]) && matches!(self.last, b'h' | b'l') {
            return Some("origin mode (X11, X14, X32)");
        }
        if self.private.is_some() || self.intermediate {
            return None;
        }
        match self.last {
            b'b' => Some("REP (X1)"),
            b'J' if self.first() == 1 => Some("ED 1 (X7)"),
            b'J' if self.first() == 2 && !alt => Some(
                "ED 2 on the primary screen, where the oracle counts rows that show \
                 nothing (X17, X36, X38)",
            ),
            b'J' if self.first() == 3 && self.end < len => {
                Some("bytes after ED 3 in the same feed")
            }
            b'P' => Some("DCH (X8)"),
            b'M' => Some(
                "DL, which scrolls a region with a top margin (X5) or deletes the top row (X44)",
            ),
            b'r' if self.first() > 1 => {
                Some("a top margin below row 1 (X5, X49), or on or past the last row (X23)")
            }
            _ => None,
        }
    }
}

/// Every `ESC [` sequence in `bytes` that has a final byte.
fn csis(bytes: &[u8]) -> impl Iterator<Item = Csi> + '_ {
    (0..bytes.len().saturating_sub(1))
        .filter(|&i| bytes[i] == 0x1b && bytes[i + 1] == b'[')
        .filter_map(|i| parse_csi(bytes, i + 2))
}

/// The sequence whose body starts at `body`, after `ESC [`.
fn parse_csi(bytes: &[u8], body: usize) -> Option<Csi> {
    let mut i = body;
    let private = bytes
        .get(i)
        .copied()
        .filter(|b| matches!(b, b'<' | b'=' | b'>' | b'?'));
    i += usize::from(private.is_some());
    let mut params = vec![0u16];
    let mut in_subparam = false;
    while let Some(&b) = bytes.get(i) {
        match b {
            b'0'..=b'9' if !in_subparam => {
                let last = params.last_mut()?;
                *last = last.saturating_mul(10).saturating_add(u16::from(b - b'0'));
            }
            b'0'..=b'9' => {}
            b':' => in_subparam = true,
            b';' => {
                params.push(0);
                in_subparam = false;
            }
            _ => break,
        }
        i += 1;
    }
    let intermediates = bytes[i..]
        .iter()
        .take_while(|b| (0x20..=0x2f).contains(*b))
        .count();
    let last = *bytes.get(i + intermediates)?;
    (0x40..=0x7e).contains(&last).then_some(Csi {
        private,
        params,
        intermediate: intermediates > 0,
        last,
        start: body - 2,
        end: i + intermediates + 1,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_and_harmless_sequences_may_be_composed() {
        for bytes in [
            &b"hello\r\n\x1b[1;31mred\x1b[0m"[..],
            b"\x1b[?1049h\x1b[2J\x1b[K\x1b[3X\x1b[@\x1b[L\x1b[S\x1b[T",
            b"\x1b[;4r\x1b[1;3r\x1b[?2;4r\x1b[2;4 r",
            b"\x1b[?1049h\x1b[?1;25h\x1b[4h\x1b7\x1b8",
            b"\x1b[3J",
            b"\x1bc\x1b[3J",
            b"\x1b(0q\x1b(B",
            b"\x1b]0;title\x07\x1b]2;t\x1b\\",
            b"a\x1bP$q",
            b"a\x1b[J",
            b"\x1b[3;5H\x1b[J\x1b[2;1Hab\x1b[0J",
            b"\x1b[?1049h\x1b[H\x1b[J",
        ] {
            assert_eq!(hazard(bytes), None, "{bytes:?}");
        }
    }

    #[test]
    fn each_divergence_input_is_kept_out() {
        let cases: [(&[u8], &str); 35] = [
            (b"\x1b[2J", "X17"),
            (b"\x1b[2J", "X38"),
            (b"\x1b[?1049h\x1b[?1049l\x1b[2J", "X17"),
            ("中".as_bytes(), "X9"),
            ("😀".as_bytes(), "X9"),
            ("中".as_bytes(), "X29"),
            ("中".as_bytes(), "X31"),
            (b"\x1b)0\x0eq\x0f", "X12"),
            (b"a\x1bcb", "X37"),
            (b"\x1bc", "X37"),
            (b"\x1bc\x1b[3Jx", "X37"),
            (b"\x1b#8", "X13"),
            (b"\x1b[?2026h", "X4"),
            (b"\x1b[?2026$p", "X4"),
            (b"\x1b[?1047h", "X15"),
            (b"\x1b[?7;6l", "X11"),
            (b"a\x1b[3b", "X1"),
            (b"\x1b[1J", "X7"),
            (b"\x1b[J", "X41"),
            (b"\x1b[H\x1b[J", "X41"),
            (b"\x1b[2;1H\x1b[0J", "X41"),
            (b"a\r\x1b[J", "X41"),
            (b"\x1b[3;5H\x1b[m\x1b[J", "X41"),
            (b"\x1b[3Jx", "ED 3"),
            (b"\x1b[2P", "X8"),
            (b"\x1b[M", "X5"),
            (b"\x1b[M", "X44"),
            (b"\x1b[2:5;4:1r", "X5"),
            (b"\x1b[2:5;4:1r", "X49"),
            (b"\x1b[9;10r", "X23"),
            ("\u{2764}\u{fe0f}".as_bytes(), "X43"),
            ("e\u{200d}é".as_bytes(), "X43"),
            ("🇫".as_bytes(), "X43"),
            (b"a\x1b]0;title", "X6"),
            (b"\x1b]0;a\x07\x1b]2;b", "X6"),
        ];
        for (bytes, row) in cases {
            let why = hazard(bytes).unwrap_or_default();
            assert!(why.contains(row), "{bytes:?}: {why:?}");
        }
        assert!(hazard(&[b'a'; MAX_FEED + 1]).is_some_and(|w| w.contains("X6")));
    }

    #[test]
    fn a_csi_is_read_with_its_parts() {
        let csi = parse_csi(b"\x1b[?12:3;;7$p", 2);
        assert_eq!(
            csi,
            Some(Csi {
                private: Some(b'?'),
                params: vec![12, 0, 7],
                intermediate: true,
                last: b'p',
                start: 0,
                end: 12,
            })
        );
        assert_eq!(parse_csi(b"\x1b[12;", 2), None);
    }
}
