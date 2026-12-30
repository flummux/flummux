//! What the agent in a pane is doing. It is kept on the pane and not on the
//! connection that reported it: some hosts open a connection for each report.

use std::collections::BTreeSet;

use super::State;
use super::notifications::News;
use crate::command::{Actor, Command, CommandError, Outcome};
use crate::floating::tree::Item;
use crate::layout::cycle;
use crate::model::{AgentState, ClientId, PaneAgent, PaneId};

impl State {
    /// Carries out `cmd`, a command only an agent has a use for: the question
    /// it may now ask, or a report about its origin pane. Any other command
    /// reports nothing and fails as [`CommandError::NoAgentPane`].
    ///
    /// # Errors
    ///
    /// For a report, [`CommandError::NoAgentPane`] if `actor` was not started
    /// inside a pane and [`CommandError::PaneNotFound`] if that pane has
    /// closed.
    pub(super) fn agent_only(
        &mut self,
        actor: &Actor,
        cmd: &Command,
    ) -> Result<Outcome, CommandError> {
        let state = match cmd {
            Command::ReportState { state } => *state,
            Command::PromptUser(_) => return Ok(Outcome::QuestionAllowed),
            _ => return Err(CommandError::NoAgentPane),
        };
        let origin = actor.origin_pane().ok_or(CommandError::NoAgentPane)?;
        let pane = self
            .pane_mut(origin)
            .ok_or(CommandError::PaneNotFound(origin))?;
        if let Some(agent) = &mut pane.agent {
            agent.report(state);
        }
        Ok(Outcome::StateReported)
    }

    /// Keeps the agent of `pane` in step with the connected agents that were
    /// started there: one comes with the first of them and goes with the
    /// last, with its state, and in between it has the label of the one
    /// connected longest. A status bar that shows agents is expanded again.
    pub(super) fn seats_changed(&mut self, pane: PaneId) {
        self.status.stale |= self.config.status.agents;
        let now = self.clock.unix_seconds();
        let started_there = self.seats().filter(|seat| seat.origin_pane == Some(pane));
        let label = started_there
            .min_by_key(|seat| seat.id)
            .map(|seat| seat.label.clone());
        let Some(pane) = self.pane_mut(pane) else {
            return;
        };
        let Some(label) = label else {
            pane.agent = None;
            return;
        };
        pane.agent.get_or_insert_with(|| PaneAgent::new(now)).label = label;
    }

    /// Works out the state shown of the agent in each pane that has one, and
    /// logs those that changed, for which a status bar that shows agents is
    /// expanded again. The person sees a pane that the client used
    /// most recently [has on show](State::has_on_show). They are notified of
    /// each agent that now waits for them or has finished, one that asks
    /// outside any pane included.
    pub(crate) fn settle_agent_states(&mut self) {
        let now = self.clock.unix_seconds();
        let client = self.most_recent_client();
        let mut asking = self.confirming_agents();
        asking.extend(self.questioning_agents());
        let origins: BTreeSet<PaneId> = self.seats().filter_map(|seat| seat.origin_pane).collect();
        let mut news = Vec::new();
        for origin in origins {
            let asks = asking.iter().any(|a| a.origin_pane() == Some(origin));
            let seen = client.is_some_and(|client| self.has_on_show(client, origin));
            let Some(agent) = self.pane_mut(origin).and_then(|pane| pane.agent.as_mut()) else {
                continue;
            };
            let changed = agent.settle(asks, seen, now);
            let state = agent.shown();
            if agent.take_finish() {
                news.push((origin, News::Finished));
            }
            if let Some((before, lasted)) = changed {
                self.status.stale |= self.config.status.agents;
                tracing::debug!(pane = %origin, ?before, ?state, lasted, "agent state changed");
                if state == AgentState::Waiting {
                    news.push((origin, News::Waits));
                }
            }
        }
        for (origin, news) in news {
            if let Some(agent) = self.spokesman(origin, &asking) {
                self.notify(agent, news);
            }
        }
        for agent in self.newly_asking_outside(&asking) {
            self.notify(agent, News::Waits);
        }
    }

    /// The commands that take `client` to the next pane whose agent waits for
    /// the person, as a choice of that pane in a `choose-tree` tree would.
    /// The agent that has waited longest comes first, then the lower pane id.
    /// From a pane in that order it is the one after it, wrapping, and from
    /// any other the first.
    ///
    /// # Errors
    ///
    /// [`CommandError::NoAgentWaiting`] if no agent waits and
    /// [`CommandError::ClientNotFound`] if `client` shows no pane.
    pub(super) fn steps_to_next_agent(
        &self,
        client: ClientId,
    ) -> Result<Vec<Command>, CommandError> {
        let focus = self
            .focus(client)
            .ok_or(CommandError::ClientNotFound(client))?;
        let mut waiting: Vec<(u64, PaneId)> = self
            .panes()
            .filter_map(|pane| {
                let agent = pane.agent.as_ref()?;
                (agent.shown() == AgentState::Waiting).then(|| (agent.since(), pane.id))
            })
            .collect();
        waiting.sort_unstable();
        let order: Vec<PaneId> = waiting.into_iter().map(|(_, pane)| pane).collect();
        let next = cycle(&order, focus.pane, true)
            .or_else(|| order.first().copied())
            .ok_or(CommandError::NoAgentWaiting)?;
        self.steps_to(client, Item::Pane(next))
    }

    /// The state shown of the agent in `pane` and when it last changed, in
    /// Unix seconds, if the pane has an agent.
    #[cfg(test)]
    pub(crate) fn agent_state(&self, pane: PaneId) -> Option<(AgentState, u64)> {
        let agent = self.pane(pane)?.agent.as_ref()?;
        Some((agent.shown(), agent.since()))
    }
}

#[cfg(test)]
mod tests {
    use crate::command::{Command, CommandError};
    use crate::state::harness::{Harness, human};

    #[test]
    fn a_command_not_for_agents_alone_is_refused() {
        let mut h = Harness::safe();
        let result = h.state.agent_only(&human(1), &Command::ListSessions);
        assert!(
            matches!(result, Err(CommandError::NoAgentPane)),
            "{result:?}"
        );
    }
}
