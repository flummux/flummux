//! The agent in a pane: what it says it is doing and what is shown of it.

use flummux_protocol::ReportedState;

/// What is shown of the agent in a pane, from the most to the least urgent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AgentState {
    /// It said that it cannot go on without the person, or it asked them
    /// something that is still open.
    Waiting,
    /// It has nothing to do any more, and the person has not seen the pane
    /// since it said so.
    Finished,
    /// It is busy with a task.
    Working,
    /// It has nothing to do.
    Idle,
    /// It has reported nothing.
    Unknown,
}

impl AgentState {
    /// The name a format gives it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            AgentState::Waiting => "waiting",
            AgentState::Working => "working",
            AgentState::Finished => "finished",
            AgentState::Idle => "idle",
            AgentState::Unknown => "unknown",
        }
    }
}

/// The agent in a pane: what it reported, what is shown of it, since when.
/// Several connections can be this one agent.
pub(crate) struct PaneAgent {
    /// The label of the connection made first of those still there, empty if
    /// it gave no name.
    pub(crate) label: String,
    /// The last report of any of its connections.
    reported: Option<ReportedState>,
    /// Whether it went from working or waiting to idle and the person has not
    /// seen the pane since.
    unseen: bool,
    /// Whether it went from working or waiting to idle and
    /// [`PaneAgent::take_finish`] has not said so yet.
    finishing: bool,
    /// The state shown, as [`PaneAgent::settle`] last worked it out.
    shown: AgentState,
    /// When `shown` last changed, in Unix seconds.
    since: u64,
}

impl PaneAgent {
    /// An agent that came at `now`, has no label yet and has reported nothing.
    pub(crate) fn new(now: u64) -> PaneAgent {
        PaneAgent {
            label: String::new(),
            reported: None,
            unseen: false,
            finishing: false,
            shown: AgentState::Unknown,
            since: now,
        }
    }

    /// Notes that it reported `state`. What is shown follows at the next
    /// [`PaneAgent::settle`].
    pub(crate) fn report(&mut self, state: ReportedState) {
        (self.unseen, self.finishing) = match state {
            ReportedState::Idle => match self.reported {
                Some(ReportedState::Working | ReportedState::Waiting) => (true, true),
                Some(ReportedState::Idle) | None => (self.unseen, self.finishing),
            },
            ReportedState::Working | ReportedState::Waiting => (false, false),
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

    /// Whether it has finished since the last call: it went from working or
    /// waiting to idle, whether or not the person has the pane on show. While
    /// it is shown as waiting, for a question or a confirmation still open, it
    /// has not yet.
    pub(crate) fn take_finish(&mut self) -> bool {
        matches!(self.shown, AgentState::Finished | AgentState::Idle)
            && std::mem::take(&mut self.finishing)
    }

    /// The state shown.
    pub(crate) fn shown(&self) -> AgentState {
        self.shown
    }

    /// When the state shown last changed, in Unix seconds.
    pub(crate) fn since(&self) -> u64 {
        self.since
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_states_go_from_the_most_to_the_least_urgent() {
        use AgentState::{Finished, Idle, Unknown, Waiting, Working};
        let mut states = [Unknown, Idle, Finished, Working, Waiting];
        states.sort();
        assert_eq!(
            states.map(AgentState::name),
            ["waiting", "finished", "working", "idle", "unknown"]
        );
    }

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
