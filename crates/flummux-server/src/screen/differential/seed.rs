//! Seeded variation of test inputs, with no dependency beyond `std`.

use std::ops::RangeInclusive;

use super::{Step, corpus};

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

    /// A number in `range`.
    fn within(&mut self, range: RangeInclusive<u16>) -> u16 {
        let span = u64::from(range.end() - range.start()) + 1;
        let offset = u16::try_from(self.next() % span).unwrap_or(0);
        range.start() + offset
    }

    /// An index below `len`, which must not be zero.
    fn index(&mut self, len: usize) -> usize {
        let len = u64::try_from(len).unwrap_or(u64::MAX);
        usize::try_from(self.next() % len).unwrap_or(0)
    }
}

/// The size a composed stream starts at, columns by rows. Its resizes keep
/// the columns.
pub(super) const COMPOSED_SIZE: (u16, u16) = (20, 6);

/// Rows a composed resize picks from.
const COMPOSED_ROWS: RangeInclusive<u16> = 1..=10;

/// Lines a composed scroll moves the view, as an offset from `-5`.
const COMPOSED_SCROLL: RangeInclusive<u16> = 0..=15;

/// `len` steps drawn by `seed`: mostly the feeds of the corpus, with
/// resizes, scrolls and returns to the live screen between them.
///
/// The steps of a composed stream meet a screen in whatever state the
/// steps before them left it, at whatever size the last resize chose. So
/// every feed of a case marked [`Case::alone`](super::Case::alone) is left
/// out, and a case is marked when any of its feeds
///
/// - leaves state behind that a later feed can trip over: insert mode,
///   origin mode, the SO shift, or a scroll region whose top margin is not
///   row 1 at some height the stream reaches (X5, X10, X11, X12, X14);
/// - does something whose result depends on where the cursor and the wide
///   characters happen to be, which a feed cannot pin once the size has
///   changed: DCH, `CSI 1 J`, ICH (which can push half of a wide character
///   off the row), or erasing at half of a wide character (X7, X8, X9);
/// - uses DL, which below the top row scrolls a region with a top margin
///   and so moves a scrolled-back view over a full history (X5);
/// - uses DECALN, which resets margins and the cursor only here (X13);
/// - sends more bytes after RIS or `CSI 3 J` in the same feed: the oracle
///   re-anchors a scrolled-back view once per read, not per sequence;
/// - is a captured app stream, which is too long to compose.
///
/// The corpus already leaves out every other input where the two backends
/// differ by design (REP, synchronized updates, `?47`, `?1047`).
///
/// Resizes change only the rows, keeping [`COMPOSED_SIZE`]'s columns. A
/// column change turns the corpus's fixed-width lines into wrapped ones,
/// and from there ordinary scrolling, erasing and printing reach X9 (a
/// wide character cut on the alternate screen), X16 and X17 (rejoining
/// wrapped lines) and X18 (coloured blanks the oracle fails to reset after
/// widening), none of which a fragment can be tagged to avoid. The
/// hand-written `Resize` cases and flummux-term's own tests cover column
/// changes instead.
pub(super) fn compose(seed: u64, len: usize) -> Vec<Step> {
    let fragments: Vec<&'static [u8]> = corpus::CASES
        .iter()
        .copied()
        .flatten()
        .filter(|c| !c.alone)
        .flat_map(|c| c.steps)
        .filter_map(|s| match s {
            Step::Feed(bytes) => Some(*bytes),
            _ => None,
        })
        .collect();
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
