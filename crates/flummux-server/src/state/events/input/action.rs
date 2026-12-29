//! What an action of a client's input that no box took does: a key runs what
//! it is bound to, and other typing goes to the pane.

use std::time::Instant;

use crate::bindings::{BindingAction, TableId};
use crate::command::{Actor, Command, CommandError, Requester};
use crate::keys::{InputAction, Key};
use crate::model::{ClientId, Focus};
use crate::state::State;
use crate::state::picker::Pick;

impl State {
    /// Runs `action`, which `client`, who is looking at `focus`, typed `at`:
    /// the pane numbers take it first if they take the client's keys, then a
    /// mouse or focus report is handled, and anything else does what it stands
    /// for, a key that repeats opening its repeat window as it runs. Returns
    /// whether it counts as a key, with the result of what it did; `None` when
    /// it did nothing. A digit that picked a pane counts as a key.
    pub(super) fn run_action(
        &mut self,
        client: ClientId,
        focus: Focus,
        action: InputAction,
        at: Instant,
    ) -> Option<(bool, Result<(), CommandError>)> {
        if let Some(pick) = self.picker_takes(client, &action, at) {
            let Pick::Pane(cmd) = pick else {
                return None;
            };
            return Some((
                true,
                self.dispatch(&Actor::Human { client }, cmd).map(|_| ()),
            ));
        }
        if let InputAction::Key { key, table } = &action {
            self.key_ran(client, key, *table);
        }
        match action {
            InputAction::Mouse(event) => {
                self.mouse(client, event);
                None
            }
            InputAction::Focus(gained) => {
                self.host_focus(client, gained);
                None
            }
            action => {
                let is_key = matches!(action, InputAction::Key { .. });
                let result = self
                    .command_for_action(client, focus, action)
                    .and_then(|key_action| self.run_key_action(client, key_action));
                Some((is_key, result))
            }
        }
    }

    /// Notes that `client` has `key`, decoded for `table`, run now, as
    /// [`PrefixDecoder::key_ran`](crate::keys::PrefixDecoder::key_ran) does.
    fn key_ran(&mut self, client: ClientId, key: &Key, table: TableId) {
        let now = self.now();
        if let Some(entry) = self.clients.get_mut(&client) {
            entry.keys.key_ran(key, table, now, &self.config.keys);
        }
    }

    /// Does `action` for `client`: runs the command, or each of several up to
    /// the first that fails, or opens the prompt.
    ///
    /// # Errors
    ///
    /// The [`CommandError`] of the first command that fails, or of a prompt
    /// for a window or session that is gone.
    fn run_key_action(
        &mut self,
        client: ClientId,
        action: BindingAction,
    ) -> Result<(), CommandError> {
        match action {
            BindingAction::Nothing => Ok(()),
            BindingAction::Run(cmd) => self.dispatch(&Actor::Human { client }, cmd).map(|_| ()),
            BindingAction::RunEach(cmds) => cmds
                .into_iter()
                .try_for_each(|cmd| self.dispatch(&Actor::Human { client }, cmd).map(drop)),
            BindingAction::Prompt(renaming) => self.open_rename_prompt(client, renaming),
            BindingAction::Search(searching) => self.open_search_prompt(client, searching),
        }
    }

    /// What `action` does when `client` is looking at `focus`.
    ///
    /// # Errors
    ///
    /// The [`CommandError`] of a bound key whose `-t` or `-s` target names
    /// nothing, or whose `-c` directory cannot be told or is relative.
    fn command_for_action(
        &self,
        client: ClientId,
        focus: Focus,
        action: InputAction,
    ) -> Result<BindingAction, CommandError> {
        match action {
            InputAction::Mouse(_) | InputAction::Focus(_) => Ok(BindingAction::Nothing),
            InputAction::Forward(bytes) | InputAction::Paste { bytes, .. } => {
                Ok(BindingAction::Run(Command::SendInput {
                    pane: focus.pane,
                    bytes,
                    typed: true,
                }))
            }
            InputAction::Key { key, table } => {
                let Some(bound) = self.config.keys.get(table, &key) else {
                    tracing::trace!(?key, ?table, "key is not bound");
                    return Ok(BindingAction::Nothing);
                };
                self.action_for(&bound.binding, Requester::Attached(client), focus)
            }
        }
    }
}
