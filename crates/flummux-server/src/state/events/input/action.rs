//! What an action of a client's input that no box took does: a key runs what
//! it is bound to, and other typing goes to the pane.

use std::time::Instant;

use crate::bindings::{TableId, rename_prompt, search_prompt};
use crate::command::{Actor, Command, CommandError, Requester};
use crate::floating::{Renaming, Searching};
use crate::keys::{InputAction, Key};
use crate::model::{ClientId, Focus};
use crate::state::State;
use crate::state::picker::Pick;

/// What a key press does.
enum KeyAction {
    /// Runs a command as the person who pressed it.
    Run(Command),
    /// Asks the person for a new name, which only a key can do.
    Prompt(Renaming),
    /// Asks the person for the text of a search, which only a key can do.
    Search(Searching),
    /// Does nothing: the key is unbound or has nothing to run.
    Nothing,
}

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

    /// Does `action` for `client`: runs the command or opens the prompt.
    ///
    /// # Errors
    ///
    /// The [`CommandError`] of the command, or of a prompt for a window or
    /// session that is gone.
    fn run_key_action(&mut self, client: ClientId, action: KeyAction) -> Result<(), CommandError> {
        match action {
            KeyAction::Nothing => Ok(()),
            KeyAction::Run(cmd) => self.dispatch(&Actor::Human { client }, cmd).map(|_| ()),
            KeyAction::Prompt(renaming) => self.open_rename_prompt(client, renaming),
            KeyAction::Search(searching) => self.open_search_prompt(client, searching),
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
    ) -> Result<KeyAction, CommandError> {
        match action {
            InputAction::Mouse(_) | InputAction::Focus(_) => Ok(KeyAction::Nothing),
            InputAction::Forward(bytes) | InputAction::Paste { bytes, .. } => {
                Ok(KeyAction::Run(Command::SendInput {
                    pane: focus.pane,
                    bytes,
                    typed: true,
                }))
            }
            InputAction::Key { key, table } => {
                let Some(bound) = self.config.keys.get(table, &key) else {
                    tracing::trace!(?key, ?table, "key is not bound");
                    return Ok(KeyAction::Nothing);
                };
                let Some(binding) = self.resolve_binding(&bound.binding, focus) else {
                    return Ok(KeyAction::Nothing);
                };
                let aimed = self.aim(binding, focus)?;
                if let Some(renaming) = rename_prompt(binding, aimed) {
                    return Ok(KeyAction::Prompt(renaming));
                }
                if let Some(searching) = search_prompt(binding, aimed) {
                    return Ok(KeyAction::Search(searching));
                }
                let requester = Requester::Attached(client);
                let command = self.command_for_binding(binding, requester, focus)?;
                Ok(command.map_or(KeyAction::Nothing, KeyAction::Run))
            }
        }
    }
}
