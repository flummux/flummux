//! Searching a pane in copy mode, and the search the pane remembers.

use super::super::State;
use crate::command::{Actor, Command, CommandError, Outcome};
use crate::copy::{
    CopySearch, LastSearch, MAX_SEARCH_BYTES, SEARCH_BUDGET, SearchDirection, SearchEnd,
    SearchLimits, SearchRun, SearchText,
};
use crate::floating::{Float, LineEntry, Opener, Searching};
use crate::model::{ClientId, PaneId};

/// The text on the bottom edge of the search prompt.
const FOOTER: &str = "Enter searches, Escape cancels";
/// The search prompt, as a message about it names it.
pub(in crate::state) const SEARCH_PROMPT: &str = "the search prompt";

impl State {
    /// Opens on `client` the prompt for the text of a search of
    /// `searching`'s pane, which starts empty. Opening a prompt is not a
    /// command: only a person's key does it, and the search it leads to runs
    /// as the person ([`State::search_entered`]).
    ///
    /// # Errors
    ///
    /// [`CommandError::NotInCopyMode`] when the pane is not in copy mode.
    pub(crate) fn open_search_prompt(
        &mut self,
        client: ClientId,
        searching: Searching,
    ) -> Result<(), CommandError> {
        if !self.in_copy_mode(searching.pane) {
            return Err(CommandError::NotInCopyMode(searching.pane));
        }
        let title = match searching.direction {
            SearchDirection::Down => "Search down",
            SearchDirection::Up => "Search up",
        };
        let entry = LineEntry::for_search(MAX_SEARCH_BYTES);
        let float = Float::taking_line(title, Some(FOOTER), entry, Opener::Search(searching));
        self.open_float(client, float);
        Ok(())
    }

    /// Searches `searching`'s pane for `text`, as the person at `client`
    /// who typed it. Empty text searches nothing. A failure is shown on the
    /// client's screen, as a failed key is.
    pub(in crate::state) fn search_entered(
        &mut self,
        client: ClientId,
        searching: Searching,
        text: &str,
    ) {
        let Some(text) = SearchText::new(text) else {
            return;
        };
        let search = CopySearch::New {
            text,
            direction: searching.direction,
        };
        let command = Command::CopyModeSearch {
            pane: searching.pane,
            search,
            count: searching.count,
        };
        self.run_typed(client, command);
    }

    /// Runs `search` on `pane`'s copy `count` times as `actor`, each from
    /// the match before, and remembers it as the pane's last search
    /// whatever it finds. A repeat repeats this copy mode's search, else
    /// the pane's, if `actor` may repeat it ([`LastSearch::repeatable_by`]).
    ///
    /// # Errors
    ///
    /// [`CommandError::NotInCopyMode`] when `pane` is not in copy mode,
    /// [`CommandError::NoSearch`] for a repeat with no search `actor` may
    /// repeat,
    /// [`CommandError::SearchNotFound`] when there is no match, and
    /// [`CommandError::SearchStopped`] when the budget ran out first.
    pub(super) fn copy_mode_search(
        &mut self,
        actor: &Actor,
        pane: PaneId,
        search: &CopySearch,
        count: u32,
    ) -> Result<Outcome, CommandError> {
        let (session, target) = self.pane_in_session_mut(pane)?;
        let rows = target.size.rows;
        let Some(mut copy) = target.copy.take() else {
            return Err(CommandError::NotInCopyMode(pane));
        };
        let last = match search {
            CopySearch::New { text, direction } => Some(LastSearch {
                text: text.clone(),
                direction: *direction,
                by: actor.agent(),
            }),
            CopySearch::Again | CopySearch::Reverse => copy
                .last_search()
                .or(target.last_search.as_ref())
                .filter(|last| last.repeatable_by(actor.agent()))
                .cloned(),
        };
        let Some(last) = last else {
            target.copy = Some(copy);
            return Err(CommandError::NoSearch);
        };
        target.last_search = Some(last.clone());
        let run = SearchRun {
            reverse: *search == CopySearch::Reverse,
            repeat: !matches!(search, CopySearch::New { .. }),
            count,
            last,
        };
        let limits = SearchLimits {
            wrap: self.config.copy.wrap_search,
            budget: SEARCH_BUDGET,
        };
        let end = copy.search(&run, &self.copy_ctx(rows), limits);
        self.restore_copy(pane, copy);
        self.mark_dirty(session);
        let text = || run.last.text.as_str().to_owned();
        match end {
            SearchEnd::Found => Ok(Outcome::CopyModeActed {
                buffer: None,
                clipboard: false,
                left: false,
            }),
            SearchEnd::Absent => Err(CommandError::SearchNotFound(text())),
            SearchEnd::Stopped => Err(CommandError::SearchStopped(text())),
        }
    }
}
