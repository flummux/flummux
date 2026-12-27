//! Running a line chosen in a `choose-tree` tree, as whoever opened it.

use crate::bindings::Template;
use crate::command::{Actor, CommandError, Requester};
use crate::floating::tree::Item;
use crate::model::ClientId;
use crate::state::State;
use crate::state::tree::Choice;

impl State {
    /// Runs `choice`, made in a tree on `client`'s screen: with no
    /// template, takes the client to the chosen item; with one, runs its
    /// command line for the item as if `client` had typed it. A person's
    /// tree runs it as the person on `client`, an agent's as that agent.
    ///
    /// # Errors
    ///
    /// The [`CommandError`] of the first command that fails, the policy's
    /// refusal included.
    pub(in crate::state) fn run_choice(
        &mut self,
        client: ClientId,
        choice: &Choice,
    ) -> Result<(), CommandError> {
        let actor = match choice.actor {
            Actor::Human { .. } => Actor::Human { client },
            agent @ Actor::Agent { .. } => agent,
        };
        if let Some(template) = &choice.options.template {
            return self.run_template(&actor, client, template, choice.item);
        }
        for cmd in self.steps_to(client, choice.item)? {
            self.dispatch(&actor, cmd)?;
        }
        Ok(())
    }

    /// Runs `template`'s command line for `item` as `actor`, typed on
    /// `client`.
    ///
    /// # Errors
    ///
    /// The [`CommandError`] of the command, or of its `-t` target.
    fn run_template(
        &mut self,
        actor: &Actor,
        client: ClientId,
        template: &Template,
        item: Item,
    ) -> Result<(), CommandError> {
        let binding = match template.binding_for(item) {
            Ok(binding) => binding,
            Err(err) => {
                tracing::warn!(%client, %err, "a checked choose-tree template did not parse");
                if let Err(shown) = self.display_message(client, err.to_string()) {
                    tracing::debug!(%client, %shown, "template error not shown");
                }
                return Ok(());
            }
        };
        let Some(focus) = self.focus(client) else {
            return Ok(());
        };
        let Some(binding) = self.resolve_binding(&binding, focus) else {
            return Ok(());
        };
        let cmd = self.command_for_binding(binding, Requester::Attached(client), focus)?;
        match cmd {
            Some(cmd) => self.dispatch(actor, cmd).map(drop),
            None => Ok(()),
        }
    }
}
