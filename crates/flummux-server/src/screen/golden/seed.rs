//! Seeded variation of test inputs, with no dependency beyond `std`.

use std::ops::RangeInclusive;

use super::hazard::hazard;
use super::{Feature, Step, corpus};

/// The largest read a split produces.
const MAX_CHUNK: u64 = 32;

/// The state a zero seed starts from, since xorshift never leaves zero.
const ZERO_SEED: u64 = 0x9e37_79b9_7f4a_7c15;

/// A xorshift64 generator: the same seed always gives the same numbers.
pub(super) struct Rng(u64);

impl Rng {
    /// A generator started from `seed`.
    pub(super) fn new(seed: u64) -> Rng {
        Rng(if seed == 0 { ZERO_SEED } else { seed })
    }

    /// The next number.
    pub(super) fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// The low 16 bits of the next number.
    fn next_u16(&mut self) -> u16 {
        let [low, high, ..] = self.next().to_le_bytes();
        u16::from_le_bytes([low, high])
    }

    /// A number in `range`.
    fn within(&mut self, range: RangeInclusive<u8>) -> u16 {
        let span = u16::from(range.end() - range.start()) + 1;
        u16::from(*range.start()) + self.next_u16() % span
    }

    /// An index below `len`. Panics if `len` is zero.
    fn index(&mut self, len: usize) -> usize {
        usize::from(self.next_u16()) % len
    }
}

/// The size a composed stream starts at, columns by rows. Its resizes keep
/// the columns.
pub(super) const COMPOSED_SIZE: (u16, u16) = (20, 6);

/// Rows a composed resize picks from.
const COMPOSED_ROWS: RangeInclusive<u8> = 1..=10;

/// Lines a composed scroll moves the view, as an offset from `-5`.
const COMPOSED_SCROLL: RangeInclusive<u8> = 0..=15;

/// `len` steps drawn by `seed`: mostly the feeds of the corpus, with
/// resizes, scrolls and returns to the live screen between them.
///
/// A composed feed meets whatever state the feeds before it left, so no
/// feed is trusted by where it came from. Each one is read, and
/// [`hazard`](super::hazard::hazard) keeps out every feed holding an input
/// that could reach a named divergence from some state. The captured app
/// streams are left out as well: they were recorded at 80 columns. Why
/// each divergence cannot be reached:
///
/// - X1 REP, X4 synchronized updates, X13 DECALN, X15 `?47`/`?1047`: no
///   feed that sends them is composed.
/// - X2 one column, X3 message layout: the columns stay at
///   [`COMPOSED_SIZE`]'s, and nothing lays out messages.
/// - X5 the view over a full history: only a scroll with a top margin
///   below row 1 moves it differently. No feed sets such a margin, nor
///   sends DL, which below the top row scrolls just such a region.
/// - X6 long OSC strings: no feed longer than 1024 bytes is composed, nor
///   one that leaves an OSC open for the next feed to grow.
/// - X7 ED 1, X8 DCH: no feed that sends them is composed.
/// - X9 half a wide character erased or cut, X10 insert mode pushing a
///   wide pair, X29 a wide character written over the one that starts a
///   wrapped row keeping the padding above, X31 a cut taking a row's
///   padding with its wrap: no feed that prints a wide character is
///   composed, so the screen never holds one.
/// - X11, X14 origin mode, and X32 the cursor report counting from the region
///   in it: no feed sets or resets it, so it stays off.
///   Nor, with X12, can leaving 1049 restore an origin mode or shift that
///   differs (X22).
/// - X12 what DECSC saves: with origin mode off and no feed sending SO,
///   both are the same whenever a cursor is saved and restored, unless a
///   row shrink lifted the saved row's line first (X24).
/// - X16 rejoining wrapped lines, X18 coloured blanks left after widening,
///   X20 the cursor moving with cells narrowing carries or pads, X26 a
///   scrolled-back view keeping its top line, X27 the cursor's line
///   rejoining history coming back on screen, X30 where a cursor in
///   the last column goes when the width changes, X46 narrowing taking blank
///   rows before any go into history, X50 the saved cursor following its
///   character, X52 widening giving back blank rows, X53 narrowing cutting
///   rows under the cursor's line: they show only when the columns change,
///   and resizes here change only the rows.
///   The hand-written `Resize` cases and flummux-term's own tests cover
///   column changes.
/// - X17 a wrapped line's continuation removed: a row shrink can still cut
///   one off, leaving the oracle a wrap marker on the last row. Rows-only
///   resizes never rejoin it, but the oracle's ED 2 on the primary screen
///   counts it when deciding which rows go to history. No feed sends ED 2
///   there: only a feed that has itself switched to the alternate screen may.
/// - X19 characters after a UTF-8 character split across reads: it
///   depends on where reads split, not on the bytes, so no feed is kept
///   out for it. Each composed stream's golden file was written at its own
///   seed's split, which the oracle got right.
/// - X40 RIS keeping the cursor's shape: the one composed feed that sets a
///   shape ends by setting the default, so no RIS meets one.
///
/// X25, DECRQM answering for mode 3, is reached: composed feeds ask about
/// it. It costs no stream its golden file, though, since the files carry
/// flummux-term's answer, so no feed is kept out for it.
///
/// X34, secondary DA answered as tmux does, is reached: composed feeds ask
/// for it. It costs no stream its golden file, since the files carry
/// flummux-term's answer, so no feed is kept out for it.
///
/// X28, DECCOLM homing the cursor on a one-row screen, is reached: composed
/// resizes reach one row and composed feeds send DECCOLM, so no feed is kept
/// out for it. It costs no stream its golden file: the streams that reach it
/// end with the same answer either way.
///
/// X33, SGR 21 keeping bold, is reached: one composed feed sends it, but no
/// stream ends with a cell printed under it on screen, so it costs no stream
/// its golden file and no feed is kept out for it.
///
/// X36, clearing a whole row ending the line that wrapped onto it, is
/// reached: composed feeds send EL, ECH, ED 0 and DECCOLM. It shows only
/// when the columns change, and resizes here change only the rows, or when
/// the oracle's ED 2 on the primary screen counts the wrap mark, and no feed
/// sends ED 2 there (X17). So it costs no stream its golden file, and no
/// feed is kept out for reaching it.
///
/// X21, CBT with no stop left of the cursor, is one of five divergences
/// that cost a composed stream its golden file (X23, X24, X42 and X51 are the
/// others): one feed clears the stops and a later one sends CBT. Keeping TBC
/// out would change every stream, so the seeds that reach it run without a
/// golden file (`NO_FILE_COMPOSED`).
///
/// X23, margins that cut to fewer than two rows being ignored, needs a top
/// on or past the last row, which on two rows or more is a top below row 1
/// and so kept out by the X5 rule: no feed sets such a margin. At one row,
/// which composed resizes reach, `CSI 1;N r` cuts to one row, so the seeds
/// that reach it run without a golden file (`NO_FILE_COMPOSED`), as X21's do.
///
/// X24, the saved cursor moving up with its row when rows shrink: feeds
/// save and restore the cursor and composed resizes shrink the rows, so a
/// restore after a shrink that lifted rows reaches it. Keeping DECSC and
/// DECRC out would change most streams, so the seeds that reach it run
/// without a golden file (`NO_FILE_COMPOSED`), as X21's do.
///
/// X51, a restore with nothing saved going home after a resize, is reached by
/// such a restore after a resize that grew the rows with lines from history.
/// The seeds whose answer it changes run without a golden file
/// (`NO_FILE_COMPOSED`), as X21's do.
///
/// X42, a wrap pending putting the cursor past the last column, is reached.
/// In 20 columns, feeds of the cases `cbt`, `tbc`, `tab stops` and `tabs past
/// the last stop` print in the last column and then tab, or tab back, by
/// themselves; others can tab where an earlier feed left the cursor. Keeping
/// them out would change every stream, so the seeds whose answer it changes
/// run without a golden file (`NO_FILE_COMPOSED`), as X21's do. BS and CUB
/// with a wrap pending could reach it too, where an earlier feed left the
/// cursor. No stream does so today, so none loses its golden file to them.
///
/// X37, RIS keeping the history, is not reached: a feed may hold RIS only
/// with `CSI 3 J` straight after it, ending the feed, which leaves the state
/// the oracle's RIS left. Other bytes after either in the same feed are kept
/// out because the oracle re-anchors a scrolled-back view once per read, not
/// per sequence, which is no divergence.
///
/// X38, a clear leaving out the bottom rows that show nothing, is not
/// reached: no feed sends ED 2 on the primary screen (X17), and a RIS is
/// followed by ED 3, which drops whatever it moved.
///
/// X39, lines in history at a clear staying there when the pane grows, is not
/// reached: no feed sends ED 2 on the primary screen (X17), and the ED 3 that
/// follows a RIS leaves no line to come back.
///
/// X41, ED 0 from the top left moving the screen into history, is not
/// reached: a feed may hold ED 0 on the primary screen only straight after
/// text or a CUP past the first column.
///
/// X44, lines deleted from the top row making no history, is not reached: no
/// feed sends DL (X5).
///
/// X45, CUU, CUD, CNL, CPL and VPR stopping at a scroll margin, could be
/// reached: some feeds leave a bottom margin above the last row and others
/// move down. No stream does so today, so none loses its golden file. One
/// that comes to do so after the corpus changes runs without a file, as X21's
/// do.
///
/// X47, SGR 5 and 6 setting blink, is reached: composed feeds send both. Only
/// stream 34 ends with a blinking cell on screen, and X42 already leaves it
/// without a golden file (`NO_FILE_COMPOSED`), so X47 costs no stream its file
/// and no feed is kept out for it.
///
/// X48, rows scrolled up in a region ending the line that wrapped below it,
/// is reached: some feeds leave a bottom margin above the last row and others
/// scroll there. It shows only when the columns change, and resizes here
/// change only the rows, or when the oracle's ED 2 on the primary screen
/// counts the wrap mark, and no feed sends ED 2 there (X17). So it costs no
/// stream its golden file, and no feed is kept out for it.
///
/// X49, lines that leave a region below the top row going into history, is
/// not reached: no feed sets a top margin below row 1 (X5).
pub(super) fn compose(seed: u64, len: usize) -> Vec<Step> {
    let fragments: Vec<&'static [u8]> = corpus::CASES
        .iter()
        .copied()
        .flatten()
        .filter(|c| c.feature != Feature::Apps)
        .flat_map(|c| c.steps)
        .filter_map(|s| match s {
            Step::Feed(bytes) if hazard(bytes).is_none() => Some(*bytes),
            _ => None,
        })
        .collect();
    assert!(!fragments.is_empty(), "no feed can be composed");
    let mut rng = Rng::new(seed);
    (0..len)
        .map(|_| composed_step(&mut rng, &fragments))
        .collect()
}

/// One composed step: a feed three times in four, else a resize, a scroll
/// or a return to the live screen.
fn composed_step(rng: &mut Rng, fragments: &[&'static [u8]]) -> Step {
    match rng.next() % 16 {
        0 | 1 => Step::Resize(COMPOSED_SIZE.0, rng.within(COMPOSED_ROWS)),
        2 | 3 => Step::Scroll(i32::from(rng.within(COMPOSED_SCROLL)) - 5),
        4 => Step::ResetScroll,
        _ => Step::Feed(fragments[rng.index(fragments.len())]),
    }
}

/// `bytes` cut into reads of 1 to 32 bytes, as a PTY might deliver them.
pub(super) fn split<'a>(bytes: &'a [u8], rng: &mut Rng) -> Vec<&'a [u8]> {
    let mut chunks = Vec::new();
    let mut rest = bytes;
    while !rest.is_empty() {
        let want = usize::try_from(rng.next() % MAX_CHUNK + 1).unwrap_or(1);
        let (chunk, tail) = rest.split_at(want.min(rest.len()));
        chunks.push(chunk);
        rest = tail;
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_is_deterministic_and_covers_the_input() {
        let input: Vec<u8> = (0..=255).cycle().take(1000).collect();
        for seed in 0..8 {
            let first = split(&input, &mut Rng::new(seed));
            let second = split(&input, &mut Rng::new(seed));
            assert_eq!(first, second, "seed {seed}");
            assert_eq!(first.concat(), input, "seed {seed}");
            assert!(
                first.iter().all(|c| (1..=32).contains(&c.len())),
                "seed {seed}"
            );
            assert!(first.len() > 1000 / 32, "seed {seed}");
        }
    }

    #[test]
    fn different_seeds_split_differently() {
        let input = [0u8; 256];
        let a = split(&input, &mut Rng::new(1));
        let b = split(&input, &mut Rng::new(2));
        assert_ne!(a, b);
    }
}
