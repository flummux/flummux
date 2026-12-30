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
    /// attached client whose terminal has focus or has not said, with the
    /// client that connected last (the highest [`ClientId`]).
    fn focused_panes(&self) -> Focused {
        let mut clients: Vec<_> = self
            .clients
            .iter()
            .filter(|(_, entry)| entry.host_focused != Some(false))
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

    /// Records that the terminal of `client` gained or lost focus. A gain
    /// that arrives once terminals are no longer asked leaves the focus
    /// unknown, since nothing would say that it was lost again.
    pub(crate) fn host_focus(&mut self, client: ClientId, gained: bool) {
        let known = !gained || self.host_reports_focus();
        self.tracking_focus(|state| {
            if let Some(entry) = state.clients.get_mut(&client) {
                entry.host_focused = known.then_some(gained);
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
mod tests {
    use crate::outbox::OutboxReceiver;
    use flummux_protocol::{MouseReport, ServerMessage};

    use super::super::harness::{Harness, P0, P1, WindowId, human};
    use crate::command::{Axis, Command, PaneTarget};
    use crate::model::ClientId;

    const CLIENT: ClientId = ClientId(1);
    const WANTS_FOCUS: &[u8] = b"\x1b[?1004h";
    const IN: &[u8] = b"\x1b[I";
    const OUT: &[u8] = b"\x1b[O";

    /// What was typed when nothing was.
    fn nothing() -> Vec<Vec<u8>> {
        Vec::new()
    }

    /// Client 1 looking at `%0` (active) and `%1`, with `focus-events` on.
    fn viewing(on: bool) -> (Harness, OutboxReceiver) {
        let mut h = Harness::with_options(|options| options.focus_events = on);
        let rx = h.client(1, 80, 24);
        h.create(Some("a"));
        h.attach(1, Some("a")).unwrap();
        h.run(
            human(1),
            Command::SplitPane {
                pane: P0,
                axis: Axis::LeftRight,
                command: None,
                cwd: None,
                focus: false,
            },
        )
        .unwrap();
        h.requests(0);
        h.requests(1);
        (h, rx)
    }

    /// `viewing(true)` with `%0` and `%1` both asking for focus reports.
    fn viewing_with_both_wanting_focus() -> (Harness, OutboxReceiver) {
        let (mut h, rx) = viewing(true);
        h.state.pane_output(P0, WANTS_FOCUS);
        h.state.pane_output(P1, WANTS_FOCUS);
        h.requests(0);
        h.requests(1);
        (h, rx)
    }

    impl Harness {
        /// `%from` was told it lost focus and `%to` that it gained it.
        fn assert_moved(&self, from: u32, to: u32) {
            assert_eq!(self.typed(from), [OUT.to_vec()]);
            assert_eq!(self.typed(to), [IN.to_vec()]);
        }

        /// Client 1's terminal loses focus, and `%0` is told.
        fn lose_host_focus(&mut self) {
            self.state.host_focus(CLIENT, false);
            assert_eq!(self.typed(0), [OUT.to_vec()]);
        }

        /// Client 1's terminal gains focus, and `%0` is told.
        fn regain_host_focus(&mut self) {
            self.state.host_focus(CLIENT, true);
            assert_eq!(self.typed(0), [IN.to_vec()]);
        }

        fn select(&mut self, pane: crate::model::PaneId) {
            let select = Command::SelectPane {
                window: WindowId(0),
                origin: None,
                target: PaneTarget::Id(pane),
            };
            self.run(human(1), select).unwrap();
        }
    }

    #[test]
    fn host_focus_in_reaches_active_pane_that_asked() {
        let (mut h, _rx) = viewing(true);
        h.state.pane_output(P0, WANTS_FOCUS);
        h.lose_host_focus();
        h.regain_host_focus();
        assert_eq!(h.typed(1), nothing());
    }

    #[test]
    fn pane_that_did_not_ask_gets_nothing() {
        let (mut h, _rx) = viewing(true);
        h.state.host_focus(CLIENT, true);
        h.select(P1);
        h.select(P0);
        assert_eq!(h.typed(0), nothing());
        assert_eq!(h.typed(1), nothing());
    }

    #[test]
    fn select_pane_sends_out_then_in() {
        let (mut h, _rx) = viewing_with_both_wanting_focus();
        h.select(P1);
        assert_eq!(h.typed(0), [OUT.to_vec()]);
        assert_eq!(h.typed(1), [IN.to_vec()]);
        h.select(P1);
        assert!(
            h.typed(0).is_empty() && h.typed(1).is_empty(),
            "no change, no report"
        );
    }

    #[test]
    fn killing_the_active_pane_focuses_the_survivor_once() {
        let (mut h, _rx) = viewing_with_both_wanting_focus();
        h.run(human(1), Command::KillPane { pane: P0 }).unwrap();
        assert_eq!(h.typed(1), [IN.to_vec()]);
    }

    #[test]
    fn option_off_sends_nothing() {
        let (mut h, _rx) = viewing(false);
        h.state.pane_output(P0, WANTS_FOCUS);
        h.state.pane_output(P1, WANTS_FOCUS);
        h.state.host_focus(CLIENT, true);
        h.select(P1);
        assert_eq!((h.typed(0), h.typed(1)), (nothing(), nothing()));
    }

    #[test]
    fn host_modes_report_the_option() {
        let (mut h, mut rx) = viewing(true);
        while rx.try_recv().is_ok() {}
        h.state.send_host_modes(CLIENT);
        assert_eq!(
            rx.try_recv().unwrap(),
            ServerMessage::HostModes {
                mouse: MouseReport::Off,
                focus_events: true,
            }
        );
    }

    /// Client 1 connected, not attached, with focus events on; session `a` has
    /// `%0`, which asked for focus reports.
    fn detached() -> (Harness, OutboxReceiver) {
        let mut h = Harness::with_options(|options| options.focus_events = true);
        let rx = h.client(1, 80, 24);
        h.create(Some("a"));
        h.state.pane_output(P0, WANTS_FOCUS);
        h.requests(0);
        (h, rx)
    }

    /// `detached()` with client 1 attached to `a`, and a session `b` whose `%1`
    /// asked for focus reports too.
    fn attached_to_a_beside_b() -> (Harness, OutboxReceiver) {
        let (mut h, rx) = detached();
        h.create(Some("b"));
        h.state.pane_output(P1, WANTS_FOCUS);
        h.attach(1, Some("a")).unwrap();
        h.requests(0);
        h.requests(1);
        (h, rx)
    }

    #[test]
    fn host_focus_out_silences_pane_switches_until_focus_returns() {
        let (mut h, _rx) = viewing_with_both_wanting_focus();
        h.lose_host_focus();
        h.select(P1);
        assert_eq!((h.typed(0), h.typed(1)), (nothing(), nothing()));
        h.state.host_focus(CLIENT, true);
        assert_eq!((h.typed(0), h.typed(1)), (nothing(), vec![IN.to_vec()]));
    }

    #[test]
    fn focus_lost_before_the_option_was_off_for_a_while_is_told_when_it_returns() {
        let (mut h, _rx) = viewing_with_both_wanting_focus();
        h.lose_host_focus();
        for on in [false, true] {
            let toml = format!("[options]\nfocus-events = {on}\n");
            h.state.apply_config(crate::testing::config_from(&toml));
        }
        h.regain_host_focus();
    }

    #[test]
    fn attach_sends_focus_in_and_detach_focus_out() {
        let (mut h, _rx) = detached();
        h.attach(1, Some("a")).unwrap();
        assert_eq!(h.typed(0), [IN.to_vec()]);
        h.detach(1);
        assert_eq!(h.typed(0), [OUT.to_vec()]);
    }

    #[test]
    fn moving_between_sessions_tells_both_panes() {
        let (mut h, _rx) = attached_to_a_beside_b();
        h.attach(1, Some("b")).unwrap();
        h.assert_moved(0, 1);
    }

    #[test]
    fn moving_a_terminal_without_focus_tells_neither_pane() {
        let (mut h, _rx) = attached_to_a_beside_b();
        h.lose_host_focus();
        h.attach(1, Some("b")).unwrap();
        assert_eq!(h.typed(0), nothing());
        assert_eq!(h.typed(1), nothing());
        h.state.host_focus(CLIENT, true);
        assert_eq!(h.typed(1), [IN.to_vec()]);
    }

    #[test]
    fn select_window_tells_both_panes() {
        let (mut h, _rx) = detached();
        h.attach(1, Some("a")).unwrap();
        let (_, second) = h.new_window(0, false);
        h.state.pane_output(second, WANTS_FOCUS);
        h.requests(0);
        h.requests(second.0);
        let select = Command::SelectWindow {
            session: crate::model::SessionId(0),
            target: crate::command::WindowTarget::Next,
        };
        h.run(human(1), select).unwrap();
        h.assert_moved(0, second.0);
    }

    #[test]
    fn focus_reports_do_not_return_a_scrolled_pane_to_live_output() {
        let (mut h, _rx) = viewing(true);
        h.state.pane_output(P0, WANTS_FOCUS);
        h.print_lines(0, 60);
        h.run(human(1), Command::ScrollPane { pane: P0, lines: 5 })
            .unwrap();
        h.lose_host_focus();
        assert_eq!(h.pane(0).screen.scroll_position().0, 5);
    }

    #[test]
    fn a_focus_report_after_the_prefix_leaves_it_pending() {
        let (mut h, _rx) = viewing_with_both_wanting_focus();
        for read in [&b"\x02"[..], IN, b"o"] {
            h.state.run_read(CLIENT, read).unwrap();
        }
        assert_eq!(h.typed(0), [OUT.to_vec()]);
        assert_eq!(h.typed(1), [IN.to_vec()]);
    }
}
