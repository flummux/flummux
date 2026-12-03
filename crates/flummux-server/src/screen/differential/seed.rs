//! Seeded variation of test inputs, with no dependency beyond `std`.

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
