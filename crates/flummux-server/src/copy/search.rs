//! Searching the copy for plain text: what a search asks for and the
//! search a pane remembers.

#[cfg(test)]
mod copy_tests;
mod marks;
mod piece;
mod scan;
#[cfg(test)]
mod tests;

pub(super) use self::marks::paint_marks;
use self::piece::Needle;
use self::scan::{Scan, Step};
use super::{CopyMode, Ctx, Pos};
use crate::model::AgentId;

/// The most bytes a search's text may hold.
pub(crate) const MAX_SEARCH_BYTES: usize = 256;

/// The bytes of text after which one search command, all its repeats
/// together, builds no further piece: it stops once it has built this
/// many, so it builds at most this and one piece of the copy's rows more.
/// A piece costs every byte of text built for it, the bytes cut off its
/// ends included, or the cells read for it when they are more.
pub(crate) const SEARCH_BUDGET: usize = 2 << 20;

/// Which way a search goes through the copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchDirection {
    /// Towards the copy's end: the next match after the cursor.
    Down,
    /// Towards the copy's start: the last match before the cursor.
    Up,
}

impl SearchDirection {
    /// The other way.
    pub(crate) fn flipped(self) -> SearchDirection {
        match self {
            SearchDirection::Down => SearchDirection::Up,
            SearchDirection::Up => SearchDirection::Down,
        }
    }
}

/// The text a search looks for: 1 to 256 bytes with no
/// control character, matched character for character.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchText(String);

impl SearchText {
    /// `text` as a search's text; `None` when it is empty, longer than
    /// [`MAX_SEARCH_BYTES`] or holds a control character.
    pub(crate) fn new(text: &str) -> Option<SearchText> {
        let fits = !text.is_empty() && text.len() <= MAX_SEARCH_BYTES;
        (fits && !text.chars().any(char::is_control)).then(|| SearchText(text.to_owned()))
    }

    /// The text.
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

/// A search in copy mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopySearch {
    /// A new search for `text`, going `direction`.
    New {
        /// What to look for.
        text: SearchText,
        /// Which way to go.
        direction: SearchDirection,
    },
    /// The pane's last search again, the way it went.
    Again,
    /// The pane's last search again, the other way.
    Reverse,
}

impl CopySearch {
    /// The `send-keys -X` name of this search.
    pub(crate) fn name(&self) -> &'static str {
        match self {
            CopySearch::New {
                direction: SearchDirection::Down,
                ..
            } => "search-forward",
            CopySearch::New {
                direction: SearchDirection::Up,
                ..
            } => "search-backward",
            CopySearch::Again => "search-again",
            CopySearch::Reverse => "search-reverse",
        }
    }
}

/// The search a pane remembers for `search-again` and `search-reverse`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LastSearch {
    /// What it looked for.
    pub(crate) text: SearchText,
    /// Which way it went.
    pub(crate) direction: SearchDirection,
    /// The agent that typed its text, or `None` when a person did.
    pub(crate) by: Option<AgentId>,
}

impl LastSearch {
    /// Whether `agent`, or a person when `None`, may repeat this search and
    /// copy the match it found. A person may do so with any search; an agent
    /// only with one whose text it typed, so that no agent is told another's
    /// text, nor whether it occurs.
    pub(crate) fn repeatable_by(&self, agent: Option<AgentId>) -> bool {
        agent.is_none_or(|agent| self.by == Some(agent))
    }
}

/// What bounds a search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SearchLimits {
    /// Whether a search that reaches one end goes on from the other.
    pub(crate) wrap: bool,
    /// The bytes of text the search may build, or the cells it may read
    /// where those are more.
    pub(crate) budget: usize,
}

/// One search command, as the copy runs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SearchRun {
    /// The search: its text and the direction it remembers.
    pub(crate) last: LastSearch,
    /// Whether this run goes against `last`'s direction.
    pub(crate) reverse: bool,
    /// Whether this run repeats a search, so it may go on where one
    /// stopped.
    pub(crate) repeat: bool,
    /// How many times to search, each from the match before.
    pub(crate) count: u32,
}

/// How a search command ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchEnd {
    /// The cursor moved to a match.
    Found,
    /// There is no match.
    Absent,
    /// The budget was spent before a match; searching again goes on.
    Stopped,
}

/// The search run in this copy mode, and where it stopped if its budget
/// ran out.
#[derive(Debug, Clone)]
pub(crate) struct Searched {
    last: LastSearch,
    needle: Needle,
    resume: Option<Resume>,
    landed: Option<Landed>,
}

/// The match a search put the cursor on, valid while the cursor is still
/// where the search put it. A match can start right of where the cursor
/// may rest, in a wrapped row's trailing blanks.
#[derive(Debug, Clone, Copy)]
struct Landed {
    cursor: Pos,
    at: Pos,
}

/// Where a stopped search goes on, valid while the cursor is still where
/// it was when the search stopped.
#[derive(Debug, Clone, Copy)]
struct Resume {
    cursor: Pos,
    scan: Scan,
}

impl CopyMode {
    /// Runs `run` from [`CopyMode::search_origin`]: moves the cursor to the
    /// match `count` matches on and shows it, or leaves everything as it was
    /// when the first search finds nothing. The run is remembered as this
    /// copy mode's search.
    pub(crate) fn search(
        &mut self,
        run: &SearchRun,
        ctx: &Ctx<'_>,
        limits: SearchLimits,
    ) -> SearchEnd {
        let direction = if run.reverse {
            run.last.direction.flipped()
        } else {
            run.last.direction
        };
        let needle = Needle::new(&run.last.text);
        let origin = self.search_origin();
        let mut landed = self.landed();
        let resume = self.searched.take().and_then(|s| {
            let same = run.repeat && s.last.text == run.last.text;
            s.resume
                .filter(|r| same && r.cursor == self.cursor && r.scan.direction() == direction)
        });
        let mut scan = resume.map_or_else(|| Scan::new(origin, direction), |r| r.scan);
        let mut budget = limits.budget;
        let mut found = false;
        let mut stopped = None;
        for _ in 0..run.count.max(1) {
            if found && budget == 0 {
                break;
            }
            match self.run_scan(scan, &needle, limits.wrap, &mut budget) {
                Step::Found(at) => {
                    found = true;
                    self.cursor = self.clamped(at, Some(ctx.keys));
                    landed = Some(Landed {
                        cursor: self.cursor,
                        at,
                    });
                    scan = Scan::new(at, direction);
                }
                Step::Absent => break,
                Step::Stopped(at) => {
                    stopped = (!found).then_some(Resume {
                        cursor: self.cursor,
                        scan: at,
                    });
                    break;
                }
            }
        }
        if found {
            self.show_line(self.cursor.line, ctx.rows);
        }
        let end = match (found, stopped.is_some()) {
            (true, _) => SearchEnd::Found,
            (false, true) => SearchEnd::Stopped,
            (false, false) => SearchEnd::Absent,
        };
        self.searched = Some(Searched {
            last: run.last.clone(),
            needle,
            resume: stopped,
            landed,
        });
        end
    }

    /// The match the last search put the cursor on, while the cursor is
    /// still there.
    fn landed(&self) -> Option<Landed> {
        let landed = self.searched.as_ref()?.landed?;
        (landed.cursor == self.cursor).then_some(landed)
    }

    /// Forgets the match the last search put the cursor on and where a
    /// stopped search goes on, keeping the search itself: the cursor has
    /// moved, so the next search starts from it.
    pub(super) fn leave_search_place(&mut self) {
        if let Some(searched) = &mut self.searched {
            searched.landed = None;
            searched.resume = None;
        }
    }

    /// Where a search starts from and where the current match is looked
    /// for: the match the cursor was put on, or else the cursor.
    pub(super) fn search_origin(&self) -> Pos {
        self.landed().map_or(self.cursor, |l| l.at)
    }

    /// The search run in this copy mode, if any.
    pub(crate) fn last_search(&self) -> Option<&LastSearch> {
        self.searched.as_ref().map(|s| &s.last)
    }

    /// Leaves the view alone when `line` is on show; else puts `line` a
    /// quarter of the view above its bottom, as tmux does, within the
    /// copy's ends.
    fn show_line(&mut self, line: usize, rows: u16) {
        let rows = rows.max(1);
        let max_top = self.max_top(rows);
        let rows = usize::from(rows);
        if (self.top..self.top + rows).contains(&line) {
            return;
        }
        let gap = (rows / 4).max(1);
        self.top = (line + gap).saturating_sub(rows).min(max_top);
    }
}
