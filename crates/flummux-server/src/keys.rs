//! The prefix key: splits a client's raw input into bytes for the pane and
//! multiplexer actions, like tmux's `C-b`.

/// The prefix key, `C-b`.
pub(crate) const PREFIX: u8 = 0x02;

/// What a client's input asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InputAction {
    /// Bytes to type into the attached pane.
    Forward(Vec<u8>),
    /// Detach the client (`C-b d`).
    Detach,
}

/// Decodes one client's input. Terminals deliver keys in arbitrary chunks, so
/// a prefix at the end of one read applies to the first byte of the next.
#[derive(Debug, Default)]
pub(crate) struct PrefixDecoder {
    /// The last byte seen was an unconsumed prefix.
    pending: bool,
}

impl PrefixDecoder {
    /// Decodes `bytes`, coalescing adjacent forwarded bytes into one action.
    pub(crate) fn feed(&mut self, bytes: &[u8]) -> Vec<InputAction> {
        let mut actions = Vec::new();
        let mut forward = Vec::new();
        for &byte in bytes {
            if !self.pending {
                if byte == PREFIX {
                    self.pending = true;
                } else {
                    forward.push(byte);
                }
                continue;
            }
            self.pending = false;
            match byte {
                PREFIX => forward.push(PREFIX),
                b'd' => {
                    flush(&mut forward, &mut actions);
                    actions.push(InputAction::Detach);
                }
                // Unbound keys are swallowed, as tmux does, so a mistyped
                // binding never leaks a stray byte into the pane.
                _ => {}
            }
        }
        flush(&mut forward, &mut actions);
        actions
    }
}

/// Moves any pending forwarded bytes into `actions` as one `Forward`.
fn flush(forward: &mut Vec<u8>, actions: &mut Vec<InputAction>) {
    if !forward.is_empty() {
        actions.push(InputAction::Forward(std::mem::take(forward)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(bytes: &[u8]) -> Vec<InputAction> {
        PrefixDecoder::default().feed(bytes)
    }

    fn forward(bytes: &[u8]) -> InputAction {
        InputAction::Forward(bytes.to_vec())
    }

    #[test]
    fn plain_bytes_forward() {
        assert_eq!(feed(b"ls\r"), [forward(b"ls\r")]);
    }

    #[test]
    fn prefix_d_detaches() {
        assert_eq!(
            feed(b"a\x02db"),
            [forward(b"a"), InputAction::Detach, forward(b"b")]
        );
    }

    #[test]
    fn double_prefix_sends_literal() {
        assert_eq!(feed(b"\x02\x02"), [forward(b"\x02")]);
        // A literal prefix joins the bytes around it rather than splitting them.
        assert_eq!(feed(b"a\x02\x02b"), [forward(b"a\x02b")]);
    }

    #[test]
    fn unbound_key_after_prefix_is_dropped() {
        assert_eq!(feed(b"\x02x"), []);
    }

    #[test]
    fn prefix_split_across_reads() {
        let mut keys = PrefixDecoder::default();
        assert_eq!(keys.feed(b"\x02"), []);
        assert_eq!(keys.feed(b"d"), [InputAction::Detach]);
    }
}
