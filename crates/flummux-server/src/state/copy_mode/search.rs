//! Searching a pane in copy mode, and the search the pane remembers.

use super::super::State;
use crate::command::{CommandError, Outcome};
use crate::copy::{CopySearch, LastSearch, SEARCH_BUDGET, SearchEnd, SearchLimits, SearchRun};
use crate::model::PaneId;

impl State {
    /// Runs `search` on `pane`'s copy `count` times, each from the match
    /// before, and remembers it as the pane's last search whatever it
    /// finds. A repeat repeats this copy mode's search, else the pane's.
    ///
    /// # Errors
    ///
    /// [`CommandError::NotInCopyMode`] when `pane` is not in copy mode,
    /// [`CommandError::NoSearch`] for a repeat with no search to repeat,
    /// [`CommandError::SearchNotFound`] when there is no match, and
    /// [`CommandError::SearchStopped`] when the budget ran out first.
    pub(super) fn copy_mode_search(
        &mut self,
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
            }),
            CopySearch::Again | CopySearch::Reverse => {
                copy.last_search().or(target.last_search.as_ref()).cloned()
            }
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
