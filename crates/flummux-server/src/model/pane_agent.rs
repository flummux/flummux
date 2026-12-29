//! The agent in a pane: what it says it is doing and what is shown of it.

use flummux_protocol::ReportedState;

/// What is shown of the agent in a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AgentState {
    /// It said that it cannot go on without the person, or it asked them
    /// something that is still open.
    Waiting,
    /// It is busy with a task.
    Working,
    /// It has nothing to do any more, and the person has not seen the pane
    /// since it said so.
    Finished,
    /// It has nothing to do.
    Idle,
    /// It has reported nothing.
    Unknown,
}

/// The agent in a pane: what it reported, what is shown of it, since when.
/// Several connections can be this one agent.
pub(crate) struct PaneAgent {
    /// The last report of any of its connections.
    reported: Option<ReportedState>,
    /// Whether it went from working or waiting to idle and the person has not
    /// seen the pane since.
    unseen: bool,
    /// The state shown, as [`PaneAgent::settle`] last worked it out.
    shown: AgentState,
    /// When `shown` last changed, in Unix seconds.
    since: u64,
}

impl PaneAgent {
    /// An agent that came at `now` and has reported nothing.
    pub(crate) fn new(now: u64) -> PaneAgent {
        PaneAgent {
            reported: None,
            unseen: false,
            shown: AgentState::Unknown,
            since: now,
        }
    }

    /// Notes that it reported `state`. What is shown follows at the next
    /// [`PaneAgent::settle`].
    pub(crate) fn report(&mut self, state: ReportedState) {
        self.unseen = match state {
            ReportedState::Idle => match self.reported {
                Some(ReportedState::Working | ReportedState::Waiting) => true,
                Some(ReportedState::Idle) | None => self.unseen,
            },
            ReportedState::Working | ReportedState::Waiting => false,
        };
        self.reported = Some(state);
    }

    /// Works out the state to show at `now`, in Unix seconds. `asks` is
    /// whether a question or confirmation of it is open, which counts as
    /// waiting whatever it reported, and `seen` whether the person has the
    /// pane on show. If the state changed: the one before, and how many
    /// seconds it lasted.
    pub(crate) fn settle(&mut self, asks: bool, seen: bool, now: u64) -> Option<(AgentState, u64)> {
        self.unseen &= !seen;
        let shown = match self.reported {
            _ if asks => AgentState::Waiting,
            Some(ReportedState::Waiting) => AgentState::Waiting,
            Some(ReportedState::Working) => AgentState::Working,
            Some(ReportedState::Idle) if self.unseen => AgentState::Finished,
            Some(ReportedState::Idle) => AgentState::Idle,
            None => AgentState::Unknown,
        };
        if shown == self.shown {
            return None;
        }
        let before = (self.shown, now.saturating_sub(self.since));
        (self.shown, self.since) = (shown, now);
        Some(before)
    }

    /// The state shown.
    pub(crate) fn shown(&self) -> AgentState {
        self.shown
    }

    /// When the state shown last changed, in Unix seconds.
    #[cfg(test)]
    pub(crate) fn since(&self) -> u64 {
        self.since
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clock_that_goes_back_is_no_error() {
        let mut agent = PaneAgent::new(100);
        agent.report(ReportedState::Working);
        assert_eq!(
            agent.settle(false, false, 40),
            Some((AgentState::Unknown, 0))
        );
        assert_eq!((agent.shown, agent.since), (AgentState::Working, 40));
    }
}
