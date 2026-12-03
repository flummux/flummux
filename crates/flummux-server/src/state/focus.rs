//! Focus events: the host terminal's focus, and the active pane changing.
//!
//! A program gets them only if it asked (mode 1004) and `focus-events` is on.
//! They are typed into the pane through [`State::dispatch`] as the client
//! looking at it.

use std::collections::BTreeMap;

use super::State;
use crate::command::{Actor, Command};
use crate::model::{ClientId, PaneId};

/// What a program that asked for focus events is told.
const FOCUS_IN: &[u8] = b"\x1b[I";
const FOCUS_OUT: &[u8] = b"\x1b[O";

/// The panes that have the user's focus, each with the client that has it.
type Focused = BTreeMap<PaneId, ClientId>;

impl State {
    /// Runs `change` and tells the panes that asked about every pane that
    /// lost or gained the user's focus: out first, then in. Host focus,
    /// attaching, detaching and every way the active pane moves are covered,
    /// because the set of focused panes is what is compared.
    pub(crate) fn tracking_focus<T>(&mut self, change: impl FnOnce(&mut State) -> T) -> T {
        if !self.config.keys.focus_events() {
            return change(self);
        }
        let before = self.focused_panes();
        let result = change(self);
        let after = self.focused_panes();
        for (&pane, &client) in &before {
            if !after.contains_key(&pane) {
                self.send_focus(client, pane, false);
            }
        }
        for (&pane, &client) in &after {
            if !before.contains_key(&pane) {
                self.send_focus(client, pane, true);
            }
        }
        result
    }

    /// The active pane of the active window of each session that has an
    /// attached client whose terminal has focus, with the client that connected
    /// last (the highest [`ClientId`]).
    fn focused_panes(&self) -> Focused {
        let mut clients: Vec<_> = self
            .clients
            .iter()
            .filter(|(_, entry)| entry.host_focused)
            .filter_map(|(&id, entry)| Some((id, entry.attached?)))
            .collect();
        clients.sort_unstable();
        clients
            .into_iter()
            .filter_map(|(client, session)| {
                let window = self.sessions.get(&session)?.active_window()?;
                Some((window.active, client))
            })
            .collect()
    }

    /// Records that the terminal of `client` gained or lost focus.
    pub(crate) fn host_focus(&mut self, client: ClientId, gained: bool) {
        self.tracking_focus(|state| {
            if let Some(entry) = state.clients.get_mut(&client) {
                entry.host_focused = gained;
            }
        });
    }

    /// Types the report into `pane` if its program asked for it. Focus
    /// reports are terminal protocol, not input, so they pass the `input`
    /// policy as the client looking at the pane.
    fn send_focus(&mut self, client: ClientId, pane: PaneId, gained: bool) {
        if !self
            .pane_input_modes(pane)
            .is_some_and(|modes| modes.focus_events)
        {
            return;
        }
        let bytes = if gained { FOCUS_IN } else { FOCUS_OUT }.to_vec();
        let send = Command::SendInput {
            pane,
            bytes,
            typed: false,
        };
        if let Err(err) = self.dispatch(&Actor::Human { client }, send) {
            tracing::debug!(%pane, "focus event not delivered: {err}");
        }
    }
}

#[cfg(test)]
mod tests;
