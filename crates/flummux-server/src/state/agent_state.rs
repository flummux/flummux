//! What an agent says it is doing, kept for the pane it runs in.

use super::State;
use crate::command::{Actor, Command, CommandError, Outcome};

impl State {
    /// Carries out `cmd`, a command only an agent has a use for: the question
    /// it may now ask, or a report about its origin pane.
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
        let Command::ReportState { .. } = cmd else {
            return Ok(Outcome::QuestionAllowed);
        };
        let origin = actor.origin_pane().ok_or(CommandError::NoAgentPane)?;
        self.pane(origin)
            .ok_or(CommandError::PaneNotFound(origin))?;
        Ok(Outcome::StateReported)
    }
}
