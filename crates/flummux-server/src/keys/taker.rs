//! What takes the keys a client types, and what that means for decoding
//! them.

/// What takes the keys a client types, as things stand before one of them
/// is decoded.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Taker {
    /// The bindings, then the pane.
    #[default]
    Pane,
    /// The bindings, then a dead pane that any key typed into it closes.
    ClosingPane,
    /// The pane numbers, which take one key of any kind.
    Numbers {
        /// Which numbers: the `nth` put on the client's screen.
        nth: u64,
    },
    /// A floating box, a warning's included.
    Box {
        /// Which box: the `nth` of the boxes and messages shown to the
        /// client, all counted together.
        nth: u64,
        /// How it takes keys.
        kind: BoxKind,
    },
    /// Nothing: keys are swallowed until the person pauses, for a question
    /// that had them just went by itself.
    Nobody,
}

/// How a floating box takes keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BoxKind {
    /// Every key, chords included, and any of them closes it: a warning.
    AnyCloses,
    /// Only its own keys, and only typed alone: it asks.
    Named,
    /// Every key, chords included: it takes a line of text.
    Every,
    /// Every key typed without the prefix: a tree.
    Unprefixed,
}

/// What a kind of box takes of the keys typed.
struct Takes {
    /// Whether a key typed without the prefix is given as a key, bound or
    /// not. A box that asks is given the bytes typed when it is not bound.
    unbound_as_keys: bool,
    /// Whether it takes a chord typed after the prefix. A tree lets chords
    /// pass.
    chords: bool,
}

impl BoxKind {
    fn takes(self) -> Takes {
        let (unbound_as_keys, chords) = match self {
            Self::AnyCloses | Self::Every => (true, true),
            Self::Named => (false, true),
            Self::Unprefixed => (true, false),
        };
        Takes {
            unbound_as_keys,
            chords,
        }
    }
}

impl Taker {
    /// Whether a key typed without the prefix is given as a key, bound or
    /// not, rather than as the bytes typed when it is not bound.
    pub(super) fn gives_keys(self) -> bool {
        self.covers_pane_and(|kind| kind.takes().unbound_as_keys)
    }

    /// Whether every byte is decoded into keys, whatever is bound: a key
    /// split across reads is then given whole.
    pub(super) fn decodes_all(self) -> bool {
        self != Self::Pane
    }

    /// Whether it can be gone after one key, so that it is never given a run
    /// of typed bytes. A box that asks is given the run whole: judged byte
    /// by byte, the first of a burst could answer it.
    pub(super) fn one_at_a_time(self) -> bool {
        self.gives_keys() || self == Self::ClosingPane
    }

    /// Whether the prefix is a key like any other.
    pub(super) fn takes_prefix(self) -> bool {
        matches!(self, Self::Numbers { .. })
    }

    /// Whether what it is given never reaches the pane, as of all that is on
    /// the client's screen over it. A key begun while it took the keys is its
    /// own: if it goes before the key ends, the rest of the key is swallowed.
    pub(crate) fn covers_pane(self) -> bool {
        self.covers_pane_and(|_| true)
    }

    /// Whether it takes a chord typed after the prefix, so that a prefix
    /// typed while it took the keys is forgotten with it.
    pub(super) fn takes_chords(self) -> bool {
        self.covers_pane_and(|kind| kind.takes().chords)
    }

    /// Whether it asks the person something: a prompt, a confirmation or a
    /// question, or the pause after a question that went by itself. What is
    /// typed then is an answer, no use of the session.
    pub(crate) fn asks(self) -> bool {
        match self {
            Self::Nobody => true,
            Self::Box { kind, .. } => matches!(kind, BoxKind::Named | BoxKind::Every),
            Self::Pane | Self::ClosingPane | Self::Numbers { .. } => false,
        }
    }

    /// Whether it covers the pane and, if it is a box, `holds` for its kind.
    fn covers_pane_and(self, holds: impl Fn(BoxKind) -> bool) -> bool {
        match self {
            Self::Pane | Self::ClosingPane => false,
            Self::Numbers { .. } | Self::Nobody => true,
            Self::Box { kind, .. } => holds(kind),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_asks_is_a_prompt_a_confirmation_a_question_or_its_pause() {
        let shown = |kind| Taker::Box { nth: 1, kind };
        for taker in [shown(BoxKind::Every), shown(BoxKind::Named), Taker::Nobody] {
            assert!(taker.asks(), "{taker:?}");
        }
        for taker in [
            Taker::Pane,
            Taker::ClosingPane,
            Taker::Numbers { nth: 1 },
            shown(BoxKind::Unprefixed),
            shown(BoxKind::AnyCloses),
        ] {
            assert!(!taker.asks(), "{taker:?}");
        }
    }
}
