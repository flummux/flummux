//! A pane's output cursor and the latest output kept for it.
//!
//! A pane's output cursor is the number of bytes of output the server has
//! read from its PTY since the pane was created. [`RecentOutput`] counts the
//! bytes fed to the pane's screen (and those a respawn dropped unfed); the
//! pane's backlog, read and not yet fed, makes up the rest.
//!
//! Once an agent has been handed a cursor on the pane, it also keeps the
//! latest [`RECENT_OUTPUT`] bytes fed, so that a wait can read from a cursor
//! taken before it began. It keeps fed bytes, not read ones: the backlog
//! already holds what is read and not yet fed, so nothing is stored twice,
//! and a wait's text comes from the same bytes in the same order whether it
//! was caught up from here or told them as they were fed. The kept bytes
//! never hold, and their buffer never allocates, more than [`RECENT_OUTPUT`]
//! bytes.
//!
//! The bytes that leave the kept bytes are stripped as they leave, so a wait
//! from any kept cursor strips as it would have from where stripping last
//! started afresh (keeping began, or a respawn started a program), at a cost
//! of the same per-byte stripping a wait does, for kept panes only.

use std::collections::VecDeque;
use std::ops::Range;

use crate::plain::Plain;

/// The most bytes of output kept for a pane: as many as a wait's text keeps.
pub(crate) const RECENT_OUTPUT: usize = flummux_protocol::MAX_WAIT_TEXT;

/// A pane's count of the output fed to its screen and, once an agent has
/// been handed a cursor on it, the latest [`RECENT_OUTPUT`] bytes of it.
#[derive(Debug, Default)]
pub(crate) struct RecentOutput {
    /// The output cursor after the last byte counted.
    end: u64,
    /// The latest bytes fed, at cursors `end - kept.len() .. end`.
    kept: VecDeque<u8>,
    /// Whether bytes fed are kept.
    keeping: bool,
    /// The output cursor where the pane's current program's output starts,
    /// while bytes of the program before it are kept too. Its output is
    /// stripped afresh from there, as its new screen read it.
    restarted: Option<u64>,
    /// The stripper as every byte that left the kept bytes since stripping
    /// last started afresh left it: the state at the oldest kept byte.
    evicted: Plain,
}

/// The kept bytes around a cursor, as [`RecentOutput::since`] gives them.
/// Each pair is the two pieces of a range of the kept bytes, in order;
/// either may be empty.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Since<'a> {
    /// The kept bytes before the cursor (or before the oldest kept byte, for
    /// a cursor older than them), from where the output of the program that
    /// printed them starts if a respawn started it: all of those for a
    /// cursor at or past the end.
    pub(crate) before: [&'a [u8]; 2],
    /// The kept bytes from the cursor on, or from the oldest kept byte for a
    /// cursor older than them, up to where a later program's output starts.
    pub(crate) from: [&'a [u8]; 2],
    /// The kept output of a program started after the cursor, to be stripped
    /// afresh, if one was.
    pub(crate) restarted: Option<[&'a [u8]; 2]>,
    /// Whether the cursor is older than the oldest kept byte, so output from
    /// it on was dropped.
    pub(crate) cut: bool,
    /// The stripper as it stands at the first byte of `before`: the evicted
    /// stripper when `before` starts at the oldest kept byte, a fresh one
    /// when it starts where a respawn started the current program.
    pub(crate) primed: Plain,
}

impl Since<'_> {
    /// Strips the kept bytes from `primed`, those in `before` only for the
    /// place, then `from`, then `restarted` afresh. Returns the stripper as
    /// they left it, the text of `from` and `restarted`, and where in it the
    /// text of `restarted` begins, if it is there.
    pub(crate) fn read(self) -> (Plain, String, Option<usize>) {
        let mut plain = self.primed;
        for bytes in self.before {
            plain.pass(bytes);
        }
        let mut text = String::new();
        for bytes in self.from {
            plain.push(bytes, &mut text);
        }
        let mut program = None;
        if let Some(restarted) = self.restarted {
            plain = Plain::default();
            program = Some(text.len());
            for bytes in restarted {
                plain.push(bytes, &mut text);
            }
        }
        (plain, text, program)
    }
}

impl RecentOutput {
    /// The output cursor after the last byte counted.
    pub(crate) fn end(&self) -> u64 {
        self.end
    }

    /// Starts keeping the bytes fed from now on. The first call allocates
    /// the whole buffer; later calls change nothing.
    pub(crate) fn keep(&mut self) {
        if !self.keeping {
            self.keeping = true;
            self.kept = VecDeque::with_capacity(RECENT_OUTPUT);
        }
    }

    /// Whether bytes fed are kept.
    #[cfg(test)]
    pub(crate) fn is_kept(&self) -> bool {
        self.keeping
    }

    /// Counts `bytes`, just fed, and keeps them if keeping. The bytes this
    /// pushes out of the kept bytes, and any of `bytes` too many to enter
    /// them, are stripped as they leave. Returns the output cursor of
    /// `bytes[0]`.
    pub(crate) fn push(&mut self, bytes: &[u8]) -> u64 {
        let at = self.end;
        let oldest = self.oldest();
        self.end = at.saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
        if self.keeping {
            let (head, incoming) = bytes.split_at(bytes.len().saturating_sub(RECENT_OUTPUT));
            let excess = (self.kept.len() + incoming.len()).saturating_sub(RECENT_OUTPUT);
            self.evict(excess, oldest);
            self.evicted.pass(head);
            self.kept.extend(incoming);
            let oldest = self.oldest();
            self.restarted = self.restarted.filter(|&start| start > oldest);
        }
        at
    }

    /// Marks where the output of a program a respawn starts in the pane
    /// begins, counting `dropped` bytes of the old program's output dropped
    /// unfed. When there are any, the kept bytes would no longer run on to
    /// what is fed next, so they are cleared. Otherwise they are kept, but
    /// only from where the old program's output starts if a respawn started
    /// it and it printed, so that the kept bytes hold the output of two
    /// programs at most. Either way, when a program's first output becomes
    /// the oldest kept byte, the evicted stripper starts afresh.
    pub(crate) fn restart(&mut self, dropped: u64) {
        self.end = self.end.saturating_add(dropped);
        if dropped > 0 {
            self.kept.clear();
            self.evicted = Plain::default();
        } else if let Some(previous) = self.restarted.filter(|&start| start < self.end) {
            let len = self.kept.len();
            let older =
                usize::try_from(previous.saturating_sub(self.oldest())).map_or(len, |n| n.min(len));
            self.kept.drain(..older);
            self.evicted = Plain::default();
        }
        self.restarted = (!self.kept.is_empty()).then_some(self.end);
    }

    /// The kept bytes before and from cursor `from`.
    pub(crate) fn since(&self, from: u64) -> Since<'_> {
        let len = self.kept.len();
        let oldest = self.oldest();
        let offset = |cursor: u64| {
            let start = cursor.clamp(oldest, self.end) - oldest;
            usize::try_from(start).map_or(len, |start| start.min(len))
        };
        let split = offset(from);
        let restarted = self.restarted.map(offset);
        let (first, last, primed) = match restarted {
            Some(start) if start <= split => (start, len, Plain::default()),
            Some(start) => (0, start, self.evicted.clone()),
            None => (0, len, self.evicted.clone()),
        };
        Since {
            before: self.slices(first..split),
            from: self.slices(split..last),
            restarted: restarted
                .filter(|&start| start > split)
                .map(|start| self.slices(start..len)),
            cut: from < oldest,
            primed,
        }
    }

    /// Strips the oldest `n` kept bytes into the evicted stripper, then
    /// drops them. `oldest` is the output cursor of the oldest kept byte,
    /// taken before the push that evicts them was counted. Where a respawn
    /// started the current program among them, the stripper starts afresh
    /// there, as the program's new screen did.
    fn evict(&mut self, n: usize, oldest: u64) {
        let mut range = 0..n;
        if let Some(start) = self.restarted {
            let mark = usize::try_from(start.saturating_sub(oldest)).unwrap_or(usize::MAX);
            if mark <= n {
                self.evicted = Plain::default();
                range.start = mark;
            }
        }
        let (front, back) = self.kept.as_slices();
        self.evicted.pass(within(front, &range, 0));
        self.evicted.pass(within(back, &range, front.len()));
        self.kept.drain(..n);
    }

    /// The output cursor of the oldest kept byte, or the end if none is.
    fn oldest(&self) -> u64 {
        self.end
            .saturating_sub(u64::try_from(self.kept.len()).unwrap_or(u64::MAX))
    }

    /// The kept bytes in `range`, as the two pieces of the ring in order.
    fn slices(&self, range: Range<usize>) -> [&[u8]; 2] {
        let (front, back) = self.kept.as_slices();
        [within(front, &range, 0), within(back, &range, front.len())]
    }
}

/// The part of `piece`, which starts at offset `offset` of the ring, that
/// falls within `range` of the ring.
fn within<'a>(piece: &'a [u8], range: &Range<usize>, offset: usize) -> &'a [u8] {
    let start = range.start.saturating_sub(offset).min(piece.len());
    let end = range.end.saturating_sub(offset).min(piece.len());
    &piece[start..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn joined(pair: [&[u8]; 2]) -> Vec<u8> {
        pair.concat()
    }

    /// The text a wait from `cursor` reads out of `out`'s kept bytes and
    /// then `then`, fed after them.
    fn read(out: &RecentOutput, cursor: u64, then: &[u8]) -> String {
        let (mut plain, mut text, _) = out.since(cursor).read();
        plain.push(then, &mut text);
        text
    }

    /// Kept output fed `old`, then a respawn that drops nothing, then `new`.
    fn restarted_between(old: &[u8], new: &[&[u8]]) -> RecentOutput {
        let mut out = RecentOutput::default();
        out.keep();
        out.push(old);
        out.restart(0);
        for bytes in new {
            out.push(bytes);
        }
        out
    }

    /// Kept output whose oldest kept byte is inside an OSC whose introducer
    /// was evicted.
    fn in_an_evicted_string() -> RecentOutput {
        let mut out = RecentOutput::default();
        out.keep();
        out.push(b"\x1b]0;");
        out.push(&vec![b'x'; RECENT_OUTPUT]);
        out
    }

    #[test]
    fn push_counts_every_byte_and_keeps_none_until_asked() {
        let mut out = RecentOutput::default();
        assert_eq!(out.push(b"abc"), 0);
        assert_eq!(out.push(b"de"), 3);
        assert_eq!(out.end(), 5);
        assert!(!out.is_kept());
        assert_eq!(joined(out.since(0).from), b"");
        assert!(out.since(0).cut);
    }

    #[test]
    fn kept_bytes_from_a_cursor_within_them() {
        let mut out = RecentOutput::default();
        out.keep();
        out.push(b"hello ");
        out.push(b"world");
        let since = out.since(6);
        assert_eq!(joined(since.before), b"hello ");
        assert_eq!(joined(since.from), b"world");
        assert!(!since.cut);
        for cursor in [11, 20] {
            let since = out.since(cursor);
            assert_eq!(joined(since.before), b"hello world", "{cursor}");
            assert_eq!(joined(since.from), b"", "{cursor}");
            assert!(!since.cut, "{cursor}");
        }
    }

    #[test]
    fn a_cursor_older_than_the_kept_bytes_starts_at_the_oldest_and_is_cut() {
        let mut out = RecentOutput::default();
        out.push(b"xy");
        out.keep();
        out.push(b"z");
        let since = out.since(0);
        assert_eq!(joined(since.before), b"");
        assert_eq!(joined(since.from), b"z");
        assert!(since.cut);
    }

    #[test]
    fn the_kept_bytes_are_the_latest_64_kib() {
        let mut out = RecentOutput::default();
        out.keep();
        for _ in 0..70 {
            out.push(&[b'a'; 1_000]);
        }
        out.push(b"end");
        assert_eq!(out.kept.len(), RECENT_OUTPUT);
        let from = joined(out.since(0).from);
        assert_eq!(from.len(), RECENT_OUTPUT);
        assert!(from.ends_with(b"end"));
        assert!(out.since(0).cut);
        assert_eq!(joined(out.since(out.end() - 3).from), b"end");
    }

    #[test]
    fn the_ring_never_grows_past_what_keep_allocated() {
        let mut out = RecentOutput::default();
        out.keep();
        let capacity = out.kept.capacity();
        let check = |out: &RecentOutput| {
            assert_eq!(out.kept.capacity(), capacity);
            assert!(out.kept.len() <= RECENT_OUTPUT);
        };
        out.push(&vec![b'a'; RECENT_OUTPUT]);
        check(&out);
        let mut big = vec![b'b'; 70_000];
        big[69_997..].copy_from_slice(b"xyz");
        out.push(&big);
        check(&out);
        for _ in 0..10 {
            out.push(b"1");
            check(&out);
        }
        assert_eq!(out.kept.len(), RECENT_OUTPUT);
        assert_eq!(joined(out.since(out.end() - 13).from), b"xyz1111111111");
    }

    #[test]
    fn a_wrapped_ring_gives_its_range_in_order() {
        let mut out = RecentOutput::default();
        out.keep();
        let mut model = Vec::new();
        let mut push = |out: &mut RecentOutput, bytes: &[u8]| {
            out.push(bytes);
            model.extend_from_slice(bytes);
        };
        push(&mut out, &vec![b'a'; RECENT_OUTPUT]);
        let most = out.kept.capacity() / 1_000 + 2;
        let mut pieces = 0;
        while out.kept.as_slices().1.is_empty() {
            assert!(pieces < most, "the ring never wrapped");
            let digit = b'0' + u8::try_from(pieces % 10).expect("a digit");
            push(&mut out, &[digit; 1_000]);
            pieces += 1;
        }
        push(&mut out, b"tail");
        let end = out.end();
        let total = model.len();
        let oldest = total - RECENT_OUTPUT;
        for k in [4, 1_004, 30_000, RECENT_OUTPUT] {
            let since = out.since(end - k as u64);
            assert_eq!(joined(since.from), &model[total - k..], "{k}");
            assert_eq!(joined(since.before), &model[oldest..total - k], "{k}");
        }
    }

    #[test]
    fn a_restart_that_dropped_bytes_counts_them_and_clears_what_was_kept() {
        let mut out = RecentOutput::default();
        out.keep();
        out.push(b"old");
        out.restart(4);
        assert_eq!(out.end(), 7);
        assert!(out.since(3).cut);
        assert_eq!(joined(out.since(3).from), b"");
        assert_eq!(out.since(3).restarted, None);
        assert_eq!(out.push(b"new"), 7);
        assert_eq!(joined(out.since(7).from), b"new");
    }

    #[test]
    fn a_restart_that_dropped_nothing_splits_the_kept_bytes_where_it_was() {
        let mut out = RecentOutput::default();
        out.keep();
        out.push(b"old");
        out.restart(0);
        out.push(b"new");
        let across = out.since(1);
        assert_eq!(joined(across.before), b"o");
        assert_eq!(joined(across.from), b"ld");
        assert_eq!(across.restarted.map(joined), Some(b"new".to_vec()));
        assert!(!across.cut);
        let within = out.since(4);
        assert_eq!(joined(within.before), b"n");
        assert_eq!(joined(within.from), b"ew");
        assert_eq!(within.restarted, None);
        let at_the_restart = out.since(3);
        assert_eq!(joined(at_the_restart.before), b"");
        assert_eq!(joined(at_the_restart.from), b"new");
        assert_eq!(at_the_restart.restarted, None);
    }

    #[test]
    fn a_read_across_a_restart_says_where_the_new_programs_text_begins() {
        let out = restarted_between(b"old", &[b"new"]);
        let (_, text, program) = out.since(1).read();
        assert_eq!((text.as_str(), program), ("ldnew", Some(2)));
        assert_eq!(out.since(4).read().2, None);
    }

    #[test]
    fn a_restart_before_any_new_output_still_splits_the_kept_bytes() {
        let mut out = RecentOutput::default();
        out.keep();
        out.push(b"old");
        out.restart(0);
        let since = out.since(1);
        assert_eq!(joined(since.from), b"ld");
        assert_eq!(since.restarted.map(joined), Some(Vec::new()));
        assert_eq!(joined(out.since(3).before), b"");
    }

    #[test]
    fn a_second_restart_keeps_only_the_output_of_the_program_it_ends() {
        let mut out = RecentOutput::default();
        out.keep();
        out.push(b"one");
        out.restart(0);
        out.push(b"two");
        out.restart(0);
        out.restart(0);
        out.push(b"three");
        let since = out.since(0);
        assert!(since.cut);
        assert_eq!(joined(since.from), b"two");
        assert_eq!(since.restarted.map(joined), Some(b"three".to_vec()));
    }

    #[test]
    fn a_restart_pushed_out_of_the_kept_bytes_is_forgotten() {
        let mut out = RecentOutput::default();
        out.keep();
        out.push(b"old");
        out.restart(0);
        out.push(&vec![b'n'; RECENT_OUTPUT]);
        assert_eq!(out.restarted, None);
        assert_eq!(out.since(3).restarted, None);
    }

    #[test]
    fn a_restart_with_nothing_kept_marks_nothing() {
        let mut out = RecentOutput::default();
        out.push(b"old");
        out.restart(0);
        assert_eq!(out.restarted, None);
    }

    #[test]
    fn a_sequence_begun_before_the_oldest_kept_byte_still_hides_its_end() {
        let out = in_an_evicted_string();
        assert_eq!(read(&out, out.end(), b"READY\x07ok"), "ok");
        assert_eq!(read(&out, out.end() - 10, b"\x07ok"), "ok");
        assert_eq!(read(&out, 0, b""), "");
        assert!(out.since(0).cut);
    }

    #[test]
    fn bytes_that_never_enter_the_kept_bytes_are_stripped_as_they_pass() {
        let mut out = RecentOutput::default();
        out.keep();
        let mut flood = b"\x1b]0;".to_vec();
        flood.extend(vec![b'x'; 70_000]);
        out.push(&flood);
        assert_eq!(read(&out, out.end(), b"READY\x07ok"), "ok");
    }

    #[test]
    fn an_eviction_across_a_restart_strips_from_the_mark_on() {
        let out = restarted_between(b"ab", &[b"\x1b]0;", &vec![b'x'; RECENT_OUTPUT - 2]]);
        assert_eq!(read(&out, out.end(), b"READY\x07ok"), "ok");
    }

    #[test]
    fn the_stripper_starts_afresh_where_an_evicted_restart_was() {
        let out = restarted_between(b"\x1b]0;", &[&vec![b'y'; RECENT_OUTPUT + 2]]);
        assert_eq!(read(&out, out.end(), b"ok"), "ok");
    }

    #[test]
    fn a_second_restart_starts_the_stripper_afresh_at_the_oldest_kept_byte() {
        let mut out = in_an_evicted_string();
        out.restart(0);
        out.push(b"two");
        out.restart(0);
        assert_eq!(read(&out, out.end() - 3, b""), "two");
    }

    #[test]
    fn a_restart_that_dropped_bytes_starts_the_stripper_afresh() {
        let mut out = in_an_evicted_string();
        out.restart(2);
        out.push(b"new");
        assert_eq!(read(&out, out.end() - 3, b""), "new");
    }

    #[test]
    fn a_cursor_at_a_restart_strips_afresh_whatever_was_evicted() {
        let mut out = in_an_evicted_string();
        out.restart(0);
        out.push(b"ok");
        assert_eq!(read(&out, out.end() - 2, b""), "ok");
        assert_eq!(out.since(out.end() - 2).primed, Plain::default());
    }
}
