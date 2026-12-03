//! Focus events: the host terminal's focus, and the active pane changing.
//!
//! A program gets them only if it asked (mode 1004) and `focus-events` is on.
//! They are typed into the pane through [`State::dispatch`] as the client
//! looking at it.

use std::collections::BTreeMap;

use super::State;
use crate::command::{Actor, Command};
use crate::model::{ClientId, PaneId, SessionId};

/// What a program that asked for focus events is told.
const FOCUS_IN: &[u8] = b"\x1b[I";
const FOCUS_OUT: &[u8] = b"\x1b[O";

/// The pane each watched session shows as active.
type Watched = BTreeMap<SessionId, PaneId>;

impl State {
    /// Runs `change` and reports every focus change it made to the panes
    /// that asked for it: out to the old pane, then in to the new one. Every
    /// way the active pane changes is covered, because it is the result that
    /// is compared.
    pub(crate) fn tracking_focus<T>(&mut self, change: impl FnOnce(&mut State) -> T) -> T {
        if !self.config.keys.focus_events() {
            return change(self);
        }
        let before = self.watched_panes();
        let result = change(self);
        for (session, from) in before {
            let Some(to) = self.watched_panes().get(&session).copied() else {
                continue;
            };
            if to != from {
                self.pane_focus_changed(Some(from), to);
            }
        }
        result
    }

    /// The active pane of each session some client is looking at.
    fn watched_panes(&self) -> Watched {
        self.sessions
            .values()
            .filter(|session| self.latest_client_of(session.id).is_some())
            .filter_map(|session| Some((session.id, session.active_window()?.active)))
            .collect()
    }

    /// Tells `from`, if it still exists, that it lost focus, and `to` that it
    /// gained it.
    pub(crate) fn pane_focus_changed(&mut self, from: Option<PaneId>, to: PaneId) {
        if let Some(from) = from {
            self.report_focus(from, false);
        }
        self.report_focus(to, true);
    }

    /// Tells the active pane of `client` that its terminal gained or lost
    /// focus.
    pub(crate) fn host_focus(&mut self, client: ClientId, gained: bool) {
        if !self.config.keys.focus_events() {
            return;
        }
        if let Some(focus) = self.focus(client) {
            self.send_focus(client, focus.pane, gained);
        }
    }

    fn report_focus(&mut self, pane: PaneId, gained: bool) {
        let client = self
            .locate(pane)
            .and_then(|loc| self.latest_client_of(loc.session));
        if let Some(client) = client {
            self.send_focus(client, pane, gained);
        }
    }

    fn send_focus(&mut self, client: ClientId, pane: PaneId, gained: bool) {
        if !self
            .pane_input_modes(pane)
            .is_some_and(|modes| modes.focus_events)
        {
            return;
        }
        let bytes = if gained { FOCUS_IN } else { FOCUS_OUT }.to_vec();
        if let Err(err) =
            self.dispatch(&Actor::Human { client }, Command::SendInput { pane, bytes })
        {
            tracing::debug!(%pane, "focus event not delivered: {err}");
        }
    }
}

#[cfg(test)]
mod tests;
