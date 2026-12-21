//! What a wait has seen of its pane's output: [`Kept`], the latest text,
//! which the state keeps for the reply, and [`Seen`], the same text as a
//! matcher keeps it, with where its pattern last looked.
//!
//! A matcher searches each piece of text it is handed once: the piece and
//! [`MATCH_OVERLAP`] bytes before it, so a match that a turn's end cut in
//! two is found once its last byte arrives, as long as it is at most that
//! long and the piece is at most [`MAX_WAIT_TEXT`] bytes. The search starts on a character boundary and sees the text before
//! it, so `^` and `\b` are judged in their true context while that text is
//! kept. Once older text is dropped, or the matcher is handed the kept text
//! afresh, the search treats where the kept text begins as the start: `^`
//! matches there and `\b` is judged at the cut. A match never joins the
//! output of two programs: where a respawn started a program, the search
//! starts afresh, as it does at the start of the kept text.

use flummux_protocol::MAX_WAIT_TEXT;

use crate::command::WaitPattern;

/// How many bytes before a new piece of text its search reaches back.
pub(super) const MATCH_OVERLAP: usize = 4_096;

/// The latest at most [`MAX_WAIT_TEXT`] bytes of text, and whether earlier
/// text was left out.
#[derive(Debug, Default)]
pub(super) struct Kept {
    /// Holds up to twice [`MAX_WAIT_TEXT`] bytes before the oldest are
    /// dropped, so that dropping them costs in proportion to what was added,
    /// not a whole window's move for every small turn.
    text: String,
    /// Whether text was dropped.
    dropped: bool,
    /// Where in `text` the text of each program a respawn started begins,
    /// in order, for those after its first byte.
    programs: Vec<usize>,
}

impl Kept {
    /// Appends `text`. Text older than the latest [`MAX_WAIT_TEXT`] bytes
    /// is left out from then on.
    pub(super) fn add(&mut self, text: &str) {
        self.text.push_str(text);
        if self.text.len() > 2 * MAX_WAIT_TEXT {
            self.drop_old();
        }
    }

    /// The latest at most [`MAX_WAIT_TEXT`] bytes, from a character
    /// boundary on.
    pub(super) fn text(&self) -> &str {
        &self.text[self.start()..]
    }

    /// Records that what is added next is the output of a program a
    /// respawn started, never searched together with the text before it.
    pub(super) fn restart(&mut self) {
        let at = self.text.len();
        if at > 0 && self.programs.last() != Some(&at) {
            self.programs.push(at);
        }
    }

    /// The latest at most [`MAX_WAIT_TEXT`] bytes, as [`Kept::text`] gives
    /// them, in one piece for each program that printed them, the last
    /// program's even when it has printed nothing yet.
    pub(super) fn pieces(&self) -> Vec<String> {
        let start = self.start();
        let later = self.programs.iter().copied().filter(|&at| at > start);
        let ends = later.clone().chain([self.text.len()]);
        std::iter::once(start)
            .chain(later)
            .zip(ends)
            .map(|(from, to)| self.text[from..to].to_owned())
            .collect()
    }

    /// Records that earlier text was left out.
    pub(super) fn mark_cut(&mut self) {
        self.dropped = true;
    }

    /// The text and whether earlier text was left out.
    pub(super) fn into_parts(mut self) -> (String, bool) {
        self.drop_old();
        (self.text, self.dropped)
    }

    /// Where the latest at most [`MAX_WAIT_TEXT`] bytes begin.
    fn start(&self) -> usize {
        latest(&self.text)
    }

    /// Drops the text before [`Kept::start`].
    fn drop_old(&mut self) {
        let start = self.start();
        if start > 0 {
            self.text.drain(..start);
            self.dropped = true;
            self.programs.retain_mut(|at| {
                *at = at.saturating_sub(start);
                *at > 0
            });
        }
    }
}

/// Where the latest at most [`MAX_WAIT_TEXT`] bytes of `text` begin, at the
/// first character boundary that leaves no more than that.
fn latest(text: &str) -> usize {
    let mut start = text.len().saturating_sub(MAX_WAIT_TEXT);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    start
}

/// The latest text a matcher has been handed, and how much of it its
/// pattern has not searched yet.
#[derive(Debug, Default)]
pub(super) struct Seen {
    /// The text, of which at most the latest [`MAX_WAIT_TEXT`] bytes are
    /// searched afresh. Text already searched is dropped only after a
    /// search, and only once there is twice that, so the text before a new
    /// piece is still there when the piece is searched, however long it is.
    text: String,
    /// Bytes appended since the last search.
    added: usize,
}

impl Seen {
    /// Appends `text`.
    pub(super) fn add(&mut self, text: &str) {
        self.added += text.len();
        self.text.push_str(text);
    }

    /// Whether `pattern` matches in what was added since the last search,
    /// or in the [`MATCH_OVERLAP`] bytes before it, from the character
    /// boundary at or before where that begins. When more than
    /// [`MAX_WAIT_TEXT`] bytes were added, only the latest that many are
    /// searched, and the search starts where they begin.
    pub(super) fn found(&mut self, pattern: &WaitPattern) -> bool {
        let added = std::mem::take(&mut self.added);
        let found = if added > MAX_WAIT_TEXT {
            self.text.drain(..latest(&self.text));
            pattern.is_match_at(&self.text, 0)
        } else {
            let mut start = self.text.len().saturating_sub(added + MATCH_OVERLAP);
            while !self.text.is_char_boundary(start) {
                start -= 1;
            }
            pattern.is_match_at(&self.text, start)
        };
        if self.text.len() > 2 * MAX_WAIT_TEXT {
            self.text.drain(..latest(&self.text));
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `source` compiled.
    fn pattern(source: &str) -> WaitPattern {
        WaitPattern::new(source).expect("compiles")
    }

    #[test]
    fn the_kept_text_comes_in_one_piece_for_each_program() {
        let mut kept = Kept::default();
        kept.restart();
        kept.add("one");
        kept.restart();
        kept.restart();
        kept.add("two");
        kept.restart();
        assert_eq!(kept.pieces(), ["one", "two", ""]);
        assert_eq!(kept.text(), "onetwo");
    }

    #[test]
    fn a_program_whose_text_was_dropped_leaves_no_piece() {
        let mut kept = Kept::default();
        kept.add("old");
        kept.restart();
        kept.add(&"x".repeat(MAX_WAIT_TEXT));
        kept.restart();
        kept.add(&"y".repeat(MAX_WAIT_TEXT + 1));
        let pieces = kept.pieces();
        assert_eq!(pieces.len(), 1, "only the y's are left");
        assert_eq!(pieces[0].len(), MAX_WAIT_TEXT);
        kept.restart();
        kept.add("z");
        assert_eq!(kept.pieces()[1], "z", "the mark moved with the text");
    }

    #[test]
    fn a_kept_text_marked_cut_says_so() {
        let mut kept = Kept::default();
        kept.add("x");
        kept.mark_cut();
        assert_eq!(kept.into_parts(), ("x".into(), true));
    }

    #[test]
    fn the_kept_text_is_the_latest_64_kib_at_a_character_boundary() {
        let mut kept = Kept::default();
        kept.add(&"é".repeat(40_000));
        kept.add("end");
        let (text, cut) = kept.into_parts();
        assert!(cut);
        assert!(text.len() <= MAX_WAIT_TEXT && text.len() > MAX_WAIT_TEXT - 4);
        assert!(text.ends_with("end"));
    }

    #[test]
    fn text_within_the_bound_is_kept_whole() {
        let mut kept = Kept::default();
        kept.add(&"x".repeat(MAX_WAIT_TEXT - 2));
        kept.add("ok");
        let (text, cut) = kept.into_parts();
        assert_eq!((text.len(), cut), (MAX_WAIT_TEXT, false));
    }

    #[test]
    fn text_added_in_small_pieces_past_the_bound_is_the_latest_64_kib() {
        let mut kept = Kept::default();
        kept.add("€");
        for _ in 0..(MAX_WAIT_TEXT + MAX_WAIT_TEXT / 2) / 4 {
            kept.add("abcd");
        }
        kept.add("€end");
        let latest = kept.text().to_owned();
        assert!(latest.len() <= MAX_WAIT_TEXT && latest.len() > MAX_WAIT_TEXT - 4);
        assert!(latest.ends_with("€end"));
        let (text, cut) = kept.into_parts();
        assert_eq!((text, cut), (latest, true));
    }

    #[test]
    fn a_search_after_the_bound_sees_only_the_latest_64_kib() {
        let p = pattern("^a");
        let mut whole = Seen::default();
        whole.add("a");
        whole.add(&"x".repeat(MAX_WAIT_TEXT - 1));
        assert!(whole.found(&p), "the a is the first of the latest 64 KiB");
        let mut past = Seen::default();
        past.add("a");
        past.add(&"x".repeat(MAX_WAIT_TEXT));
        assert!(!past.found(&p), "the a left the kept text");
    }

    #[test]
    fn a_match_split_across_adds_is_found() {
        let ok = pattern("BUILD OK");
        let mut seen = Seen::default();
        seen.add("BUI");
        assert!(!seen.found(&ok));
        seen.add("LD OK");
        assert!(seen.found(&ok));
    }

    /// Whether `READY` is found once a search has seen `RE` and the next
    /// piece is `ADY` and `filler` bytes.
    fn ready_split_before(filler: usize) -> bool {
        let ready = pattern("READY");
        let mut seen = Seen::default();
        seen.add("RE");
        assert!(!seen.found(&ready));
        seen.add(&format!("ADY{}", "x".repeat(filler)));
        seen.found(&ready)
    }

    #[test]
    fn a_match_split_before_a_piece_of_64_kib_is_found() {
        assert!(ready_split_before(MAX_WAIT_TEXT - 3), "RE is the overlap");
    }

    #[test]
    fn a_match_split_before_a_piece_past_the_bound_is_not_found() {
        assert!(!ready_split_before(MAX_WAIT_TEXT), "ADY left unsearched");
    }

    #[test]
    fn a_match_of_4_kib_across_adds_is_found() {
        let p = pattern("<x*>");
        let mut seen = Seen::default();
        seen.add(&format!("<{}", "x".repeat(4_000)));
        assert!(!seen.found(&p));
        seen.add(&format!("{}>", "x".repeat(80)));
        assert!(seen.found(&p));
    }

    #[test]
    fn a_match_longer_than_the_overlap_across_reads_is_not_found() {
        let p = pattern("<x*>");
        let mut seen = Seen::default();
        seen.add(&format!("<{}", "x".repeat(5_000)));
        assert!(!seen.found(&p));
        seen.add(">");
        assert!(!seen.found(&p), "the documented limit: 4 KiB plus one turn");
    }

    #[test]
    fn anchors_see_the_text_before_the_overlap() {
        let p = pattern(r"\bok");
        let mut seen = Seen::default();
        seen.add(&"x".repeat(5_000));
        assert!(!seen.found(&p));
        seen.add("ok");
        assert!(!seen.found(&p), "…xok has no word boundary");
    }

    #[test]
    fn the_search_starts_at_the_character_the_overlap_begins_inside() {
        let p = pattern("€x+y");
        let mut seen = Seen::default();
        seen.add(&format!("a€{}", "x".repeat(4_094)));
        assert!(!seen.found(&p));
        seen.add("y");
        assert!(seen.found(&p), "4,096 bytes back is inside the €");
    }
}
