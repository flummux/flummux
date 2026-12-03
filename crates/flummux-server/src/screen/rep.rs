//! Finding the end of every `CSI n b` (REP) in a byte stream.

/// Where in an escape sequence the stream is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Position {
    /// Not inside one.
    #[default]
    Ground,
    /// After `ESC`.
    Escape,
    /// After `ESC [`, before the final byte.
    Csi,
}

/// A scanner for `CSI … b`, which survives a sequence split across reads.
///
/// It over-approximates: anything that might be REP counts, because a missed
/// one is a bug and a spurious one costs a single row trim.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct RepScanner(Position);

const ESC: u8 = 0x1b;
/// The one-byte form of `ESC [`.
const C1_CSI: u8 = 0x9b;

impl RepScanner {
    /// The offsets in `bytes` just past each `b` that ends a CSI sequence.
    pub(super) fn ends_in(&mut self, bytes: &[u8]) -> Vec<usize> {
        let mut ends = Vec::new();
        for (at, &byte) in bytes.iter().enumerate() {
            self.0 = match (self.0, byte) {
                (_, ESC) => Position::Escape,
                (Position::Csi, b'b') => {
                    ends.push(at + 1);
                    Position::Ground
                }
                (_, C1_CSI)
                | (Position::Escape, b'[')
                | (Position::Csi, 0x00..=0x17 | 0x19 | 0x1c..=0x3f) => Position::Csi,
                _ => Position::Ground,
            };
        }
        ends
    }
}
