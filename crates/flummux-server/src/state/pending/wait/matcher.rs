//! A wait's matcher, which runs its pattern off the state task.
//!
//! A search can cost far more than the text it reads: a pattern of 1,024
//! bytes over text built to defeat it costs about 13 ms per KiB searched
//! (Apple M2, release build), and the agent that chose the pattern can also
//! choose what its own pane prints. So the state task never searches. Each
//! turn it strips what a wait's pane printed to plain text, keeps the latest
//! of it for the reply, and hands the turn's text to the wait's [`Matcher`]
//! through its [`Feed`] without waiting. The matcher keeps its own copy of
//! the text, searches each piece once with [`MATCH_OVERLAP`] bytes before
//! it, and reports a match to the state task, which ends the wait.
//!
//! The queue between them holds [`MATCH_QUEUE`] pieces. When it has one
//! slot left, the feed sends a marker instead and is behind: it sends
//! nothing more until the matcher reaches the marker and says so. Then the
//! feed hands it the whole of the kept text to search afresh. So once
//! output pauses the pattern has been searched against the latest kept
//! text, but text that was printed and left the kept text while the feed
//! was behind may never be searched.
//!
//! The text a wait caught up on when it began can come from before and
//! after a respawn. The feed then tells the matcher, between the text of the
//! two programs, to search what follows without the text before it, and the
//! kept text it hands afresh comes in one piece per program, each searched
//! on its own, so that no match joins the output of two programs.
//!
//! [`MATCH_OVERLAP`]: super::seen::MATCH_OVERLAP

use tokio::sync::mpsc;

use super::seen::{Kept, Seen};
use crate::command::WaitPattern;

/// How many pieces of text may wait for a matcher, its marker included.
pub(super) const MATCH_QUEUE: usize = 4;

/// Which matcher a report comes from. The state numbers them from its
/// start, so a report from a matcher whose wait has ended is never taken
/// for another's, whatever request ids an agent reuses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MatcherId(pub(super) u64);

/// What the state hands a matcher.
#[derive(Debug)]
pub(crate) enum Chunk {
    /// What a turn added to the kept text.
    Text(String),
    /// What follows in the text the wait caught up on was printed by the
    /// program a respawn started: it is searched without the text before it.
    Restart,
    /// The feed is behind: it sends nothing more until told it was reached.
    Behind,
    /// All of the kept text, in one piece per program that printed it, each
    /// searched afresh on its own, in place of what came before.
    Afresh(Vec<String>),
}

/// What a matcher tells the state task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WaitReport {
    /// The matcher.
    pub(super) matcher: MatcherId,
    /// What it found.
    pub(super) found: Found,
}

/// What a matcher found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Found {
    /// The pattern matched.
    Match,
    /// It reached the marker of a feed that is behind.
    CaughtUp,
}

/// Runs a wait's pattern over the text its feed hands it, one search at a
/// time.
#[derive(Debug)]
pub(crate) struct Matcher {
    id: MatcherId,
    pattern: WaitPattern,
    seen: Seen,
    rx: mpsc::Receiver<Chunk>,
}

impl Matcher {
    /// A matcher numbered `id`, searching for `pattern` in what comes on
    /// `rx`.
    pub(super) fn new(id: MatcherId, pattern: WaitPattern, rx: mpsc::Receiver<Chunk>) -> Matcher {
        Matcher {
            id,
            pattern,
            seen: Seen::default(),
            rx,
        }
    }

    /// The next piece to search, or `None` once there is nothing more to
    /// do: its wait has ended, dropping the feed, or it has matched. What
    /// was queued for an ended wait is not searched.
    pub(crate) async fn next(&mut self) -> Option<Chunk> {
        if self.rx.is_closed() {
            return None;
        }
        self.rx.recv().await
    }

    /// The next piece queued, as [`Matcher::next`] gives it, without
    /// waiting.
    #[cfg(test)]
    pub(crate) fn try_next(&mut self) -> Option<Chunk> {
        if self.rx.is_closed() {
            return None;
        }
        self.rx.try_recv().ok()
    }

    /// Searches `chunk` and says what the state should hear of it, if
    /// anything. After a match it takes nothing more.
    pub(crate) fn search(&mut self, chunk: Chunk) -> Option<WaitReport> {
        let found = match chunk {
            Chunk::Text(text) => self.found_in(&text),
            Chunk::Restart => {
                self.seen = Seen::default();
                None
            }
            Chunk::Afresh(pieces) => self.afresh(&pieces),
            Chunk::Behind => Some(Found::CaughtUp),
        }?;
        if found == Found::Match {
            self.rx.close();
        }
        Some(WaitReport {
            matcher: self.id,
            found,
        })
    }

    /// Searches each of `pieces` afresh, in order, until one matches. What
    /// follows is searched with the last of them.
    fn afresh(&mut self, pieces: &[String]) -> Option<Found> {
        pieces.iter().find_map(|piece| {
            self.seen = Seen::default();
            if piece.is_empty() {
                None
            } else {
                self.found_in(piece)
            }
        })
    }

    /// Adds `text` and searches it.
    fn found_in(&mut self, text: &str) -> Option<Found> {
        self.seen.add(text);
        self.seen.found(&self.pattern).then_some(Found::Match)
    }
}

/// The state's end of a wait's matcher.
#[derive(Debug, Default)]
pub(super) enum Feed {
    /// No text has needed searching yet, so there is no matcher.
    #[default]
    Unstarted,
    /// Text goes to the matcher numbered `id` through `tx`.
    Open {
        tx: mpsc::Sender<Chunk>,
        id: MatcherId,
        /// The marker is sent and the matcher has not reached it.
        behind: bool,
    },
}

impl Feed {
    /// Hands `text`, what a turn added to the kept text, to the matcher,
    /// without waiting. The first text starts it: `start` makes the
    /// matcher, reading from the queue it is given, and it is returned for
    /// the event loop to run.
    pub(super) fn send(
        &mut self,
        text: String,
        start: impl FnOnce(mpsc::Receiver<Chunk>) -> Matcher,
    ) -> Option<Matcher> {
        match self {
            Feed::Unstarted => {
                let (tx, rx) = mpsc::channel(MATCH_QUEUE);
                let matcher = start(rx);
                let id = matcher.id;
                *self = Feed::Open {
                    tx,
                    id,
                    behind: false,
                };
                self.queue(Chunk::Text(text));
                Some(matcher)
            }
            Feed::Open { .. } => {
                self.hand(Chunk::Text(text));
                None
            }
        }
    }

    /// Tells the matcher that what follows in the text the wait caught up on
    /// was printed by the program a respawn started, so that it searches it
    /// without the text before it. A feed that is behind sends nothing: the
    /// kept text it hands afresh is split where the program started.
    pub(super) fn restart(&mut self) {
        self.hand(Chunk::Restart);
    }

    /// The matcher reached the marker: hands it all of `kept`, one piece per
    /// program, to search afresh. Nothing is sent unless the feed is behind.
    pub(super) fn afresh(&mut self, kept: &Kept) {
        if let Feed::Open { behind, .. } = self
            && std::mem::take(behind)
        {
            self.queue(Chunk::Afresh(kept.pieces()));
        }
    }

    /// Queues `chunk` for a started matcher, or the marker in its place
    /// when the queue has one slot left, which puts the feed behind. A feed
    /// that is behind, or has no matcher, sends nothing.
    fn hand(&mut self, chunk: Chunk) {
        if let Feed::Open { tx, behind, .. } = self
            && !*behind
        {
            let chunk = if tx.capacity() > 1 {
                chunk
            } else {
                *behind = true;
                Chunk::Behind
            };
            self.queue(chunk);
        }
    }

    /// Whether the matcher numbered `id` is this feed's.
    pub(super) fn is(&self, id: MatcherId) -> bool {
        matches!(self, Feed::Open { id: mine, .. } if *mine == id)
    }

    /// Queues `chunk`. The feed never sends more than the queue holds, so
    /// it fails only once the matcher has stopped, after a match: then the
    /// wait is about to end and the text is not needed.
    fn queue(&self, chunk: Chunk) {
        if let Feed::Open { tx, .. } = self
            && tx.try_send(chunk).is_err()
        {
            tracing::trace!("a wait's matcher has stopped; text not handed to it");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `source` compiled.
    fn pattern(source: &str) -> WaitPattern {
        WaitPattern::new(source).expect("compiles")
    }

    /// A feed whose first text, `first`, started the matcher it returns,
    /// numbered 7, searching for `source`.
    fn started(source: &str, first: &str) -> (Feed, Matcher) {
        let mut feed = Feed::default();
        let start = |rx| Matcher::new(MatcherId(7), pattern(source), rx);
        let matcher = feed.send(first.to_owned(), start).expect("started");
        (feed, matcher)
    }

    /// What `matcher` reports for each chunk queued for it, in order.
    fn searched(matcher: &mut Matcher) -> Vec<Found> {
        let mut found = Vec::new();
        while let Some(chunk) = matcher.try_next() {
            found.extend(matcher.search(chunk).map(|report| report.found));
        }
        found
    }

    /// Text handed to the matcher, as the state sends it.
    fn text(text: &str) -> Chunk {
        Chunk::Text(text.to_owned())
    }

    /// Asserts that `matcher`, searching for `ok`, finds nothing in what is
    /// queued for it and then `first`, sent unless empty, and then finds `ok`.
    fn matches_only_at_ok(feed: &mut Feed, matcher: &mut Matcher, first: &str) {
        if !first.is_empty() {
            assert!(feed.send(first.to_owned(), unreachable).is_none());
        }
        assert_eq!(searched(matcher), []);
        assert!(feed.send("ok".to_owned(), unreachable).is_none());
        assert_eq!(searched(matcher), [Found::Match]);
    }

    /// A wait's kept text, `text`, all printed by one program.
    fn kept(text: &str) -> Kept {
        let mut kept = Kept::default();
        kept.add(text);
        kept
    }

    #[test]
    fn a_restart_keeps_a_match_from_joining_two_programs_output() {
        let (mut feed, mut matcher) = started("ok", "o");
        feed.restart();
        matches_only_at_ok(&mut feed, &mut matcher, "k");
    }

    #[test]
    fn afresh_searches_each_programs_piece_on_its_own() {
        let mut matcher = Matcher::new(MatcherId(1), pattern("ok"), mpsc::channel(1).1);
        let pieces = |pieces: &[&str]| Chunk::Afresh(pieces.iter().map(|&p| p.into()).collect());
        assert_eq!(matcher.search(pieces(&["o", "k"])).map(|r| r.found), None);
        assert_eq!(matcher.search(pieces(&["o", ""])).map(|r| r.found), None);
        assert_eq!(
            matcher.search(text("k")).map(|r| r.found),
            None,
            "the last program printed nothing yet"
        );
        assert_eq!(
            matcher.search(pieces(&["x", "ok"])).map(|r| r.found),
            Some(Found::Match)
        );
    }

    #[test]
    fn a_restart_when_the_queue_is_nearly_full_puts_the_feed_behind() {
        let (mut feed, mut matcher) = started("ok", "o");
        for piece in ["b", "c"] {
            assert!(feed.send(piece.to_owned(), unreachable).is_none());
        }
        feed.restart();
        let mut text = Kept::default();
        text.add("obc");
        text.restart();
        text.add("k");
        assert_eq!(searched(&mut matcher), [Found::CaughtUp]);
        feed.afresh(&text);
        assert_eq!(searched(&mut matcher), [], "o and k are two programs'");
    }

    #[test]
    fn the_first_text_starts_the_matcher_and_is_searched() {
        let (feed, mut matcher) = started("ok", "all ok");
        assert!(feed.is(MatcherId(7)));
        assert!(!feed.is(MatcherId(8)));
        assert_eq!(searched(&mut matcher), [Found::Match]);
    }

    #[test]
    fn a_match_split_across_texts_is_reported_once_and_the_matcher_stops() {
        let (mut feed, mut matcher) = started("BUILD OK", "BUI");
        assert_eq!(searched(&mut matcher), []);
        assert!(feed.send("LD OK".to_owned(), unreachable).is_none());
        assert_eq!(searched(&mut matcher), [Found::Match]);
        assert!(feed.send("BUILD OK".to_owned(), unreachable).is_none());
        assert!(
            matcher.try_next().is_none(),
            "nothing is searched after a match"
        );
    }

    #[test]
    fn afresh_searches_all_of_the_text_it_is_given() {
        let mut matcher = Matcher::new(MatcherId(1), pattern("ok"), mpsc::channel(1).1);
        assert_eq!(matcher.search(text("o")).map(|r| r.found), None);
        let afresh = Chunk::Afresh(vec![format!("ok{}", "x".repeat(5_000))]);
        assert_eq!(matcher.search(afresh).map(|r| r.found), Some(Found::Match));
    }

    #[test]
    fn afresh_replaces_what_the_matcher_had() {
        let mut matcher = started("<x>", "<").1;
        assert_eq!(searched(&mut matcher), []);
        let afresh = Chunk::Afresh(vec!["x".to_owned()]);
        assert_eq!(matcher.search(afresh).map(|r| r.found), None);
        assert_eq!(
            matcher.search(text(">")).map(|r| r.found),
            None,
            "the < is gone"
        );
    }

    #[test]
    fn a_full_queue_puts_the_feed_behind_until_the_matcher_catches_up() {
        let (mut feed, mut matcher) = started("ok", "a");
        for piece in ["b", "c", "d", "e", "o", "k"] {
            assert!(feed.send(piece.to_owned(), unreachable).is_none());
        }
        let queued: Vec<_> = std::iter::from_fn(|| matcher.try_next()).collect();
        let pieces: Vec<_> = queued.iter().map(Chunk::text).collect();
        assert_eq!(pieces, [Some("a"), Some("b"), Some("c"), None]);
        assert!(matches!(queued[MATCH_QUEUE - 1], Chunk::Behind));
        let reports: Vec<_> = queued
            .into_iter()
            .filter_map(|c| matcher.search(c))
            .collect();
        assert_eq!(
            reports.iter().map(|r| r.found).collect::<Vec<_>>(),
            [Found::CaughtUp]
        );
        feed.afresh(&kept("abcdeok"));
        assert_eq!(
            searched(&mut matcher),
            [Found::Match],
            "ok came while behind"
        );
    }

    #[test]
    fn a_feed_caught_up_sends_text_again() {
        let (mut feed, mut matcher) = started("ok", "a");
        for piece in ["b", "c", "d"] {
            assert!(feed.send(piece.to_owned(), unreachable).is_none());
        }
        assert_eq!(searched(&mut matcher), [Found::CaughtUp]);
        feed.afresh(&kept("abcd"));
        matches_only_at_ok(&mut feed, &mut matcher, "");
    }

    #[test]
    fn afresh_when_not_behind_sends_nothing() {
        let (mut feed, mut matcher) = started("ok", "a");
        assert_eq!(searched(&mut matcher), []);
        feed.afresh(&kept("ok"));
        assert!(matcher.try_next().is_none());
    }

    #[test]
    fn a_feed_whose_matcher_is_gone_drops_its_text() {
        let (mut feed, matcher) = started("ok", "a");
        drop(matcher);
        assert!(feed.send("ok".to_owned(), unreachable).is_none());
    }

    impl Chunk {
        /// The text of a turn's piece, `None` for any other chunk.
        fn text(&self) -> Option<&str> {
            match self {
                Chunk::Text(text) => Some(text),
                _ => None,
            }
        }
    }

    /// A start that must not be called: the feed has its matcher.
    fn unreachable(_: mpsc::Receiver<Chunk>) -> Matcher {
        panic!("the matcher is already started")
    }
}
