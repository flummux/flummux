//! Bells: the panes that rang since the last render, and the alert each
//! client viewing their session gets, as `bell-action` and `visual-bell` say.

use std::collections::BTreeSet;

use flummux_config::{BellAction, VisualBell};

use super::{PaneLoc, State};
use crate::model::{ClientId, SessionId, WindowId};
use crate::outbox::Delivery;

impl State {
    /// Records that a pane at `at` rang its bell: its window rings at the
    /// next render, once however many bells it rang.
    pub(super) fn rang(&mut self, at: PaneLoc) {
        let window = (at.session, at.window);
        if !self.rung.contains(&window) {
            self.rung.push(window);
        }
    }

    /// Alerts the clients viewing each session whose windows rang since the
    /// last render, once per client, and forgets the rings: a session no
    /// client views drops them. `bell-action` picks the windows that alert,
    /// judged against the session's active window now; `visual-bell` makes
    /// the alert a bell on the host terminal, a message, or both.
    pub(super) fn deliver_bells(&mut self) {
        let rung = std::mem::take(&mut self.rung);
        let sessions: BTreeSet<SessionId> = rung.iter().map(|&(session, _)| session).collect();
        let visual = self.config.bells.visual;
        for session in sessions {
            let Some(text) = self.alert_text_of(session, &rung) else {
                continue;
            };
            for client in self.clients_attached_to(session) {
                if matches!(visual, VisualBell::Off | VisualBell::Both) {
                    self.ring_client(client);
                }
                if matches!(visual, VisualBell::On | VisualBell::Both)
                    && let Err(err) = self.display_message(client, text.clone())
                {
                    tracing::debug!(%client, %err, "bell message not shown");
                }
            }
        }
    }

    /// Rings the host terminal's bell of `client`. A client whose outbox is
    /// full misses it, quietly: a program ringing in a loop would otherwise
    /// log on every render.
    pub(super) fn ring_client(&self, client: ClientId) {
        let Some(entry) = self.clients.get(&client) else {
            return;
        };
        match entry.tx.send_bell() {
            Delivery::Sent => {}
            Delivery::Full => tracing::trace!(%client, "client outbox full; bell dropped"),
            Delivery::Closed => tracing::debug!(%client, "client already disconnected"),
        }
    }

    /// What the clients of `session` are told of the windows of it in
    /// `rung` that `bell-action` lets alert, or `None` when none does.
    fn alert_text_of(&self, session: SessionId, rung: &[(SessionId, WindowId)]) -> Option<String> {
        let entry = self.sessions.get(&session)?;
        let action = self.config.bells.action;
        let alerting: Vec<(bool, u32)> = rung
            .iter()
            .filter(|&&(of, _)| of == session)
            .filter_map(|(_, window)| entry.windows.get(window))
            .map(|window| (window.id == entry.active, window.index))
            .filter(|&(active, _)| alerts(action, active))
            .collect();
        let current = alerting.iter().any(|&(active, _)| active);
        let lowest = alerting.iter().map(|&(_, index)| index).min()?;
        Some(alert_text(current, lowest))
    }
}

/// Whether a bell in a window that is its session's active one, if
/// `active`, alerts under `action`.
fn alerts(action: BellAction, active: bool) -> bool {
    match action {
        BellAction::Any => true,
        BellAction::Ignored => false,
        BellAction::Current => active,
        BellAction::Other => !active,
    }
}

/// The message a visual bell shows: the current window when the active
/// window rang, else the window at `index`, the lowest of those that rang.
fn alert_text(active: bool, index: u32) -> String {
    if active {
        "Bell in current window".to_owned()
    } else {
        format!("Bell in window {index}")
    }
}

#[cfg(test)]
mod tests {
    use flummux_protocol::{ServerMessage, Size};

    use super::super::harness::{Harness, INPUT_BACKLOG, P0, P1, P2, drain, row_message};
    use crate::model::{ClientId, PaneId};
    use crate::outbox::{self, OutboxReceiver};
    use crate::testing::config_from;

    /// Clients 1 and 2 (80x24) viewing session `a` (`$0`), whose active
    /// window (index 0) holds `%0` and whose hidden window (index 1) holds
    /// `%1`, under the `[options]` lines `options`, with every message so
    /// far taken. The receivers are the clients' outboxes.
    fn ringing(options: &str) -> (Harness, [OutboxReceiver; 2]) {
        let config = config_from(&format!("[options]\n{options}\n"));
        let size = Size::new(80, 24);
        let (mut h, first) = Harness::viewing_configured(config, INPUT_BACKLOG, size);
        let second = h.client(2, size.cols, size.rows);
        h.attach(2, Some("a")).unwrap();
        h.new_window(0, false);
        let mut rxs = [first, second];
        h.state.render_dirty();
        bells(&mut rxs);
        (h, rxs)
    }

    /// How many bells each client was sent since the last look.
    fn bells(rxs: &mut [OutboxReceiver; 2]) -> [usize; 2] {
        rxs.each_mut().map(|rx| {
            let sent = drain(rx);
            sent.iter().filter(|m| **m == ServerMessage::Bell).count()
        })
    }

    /// Has `pane` ring `count` bells in one read, then renders once.
    fn ring(h: &mut Harness, pane: PaneId, count: usize) {
        h.state.pane_output(pane, &vec![0x07; count]);
        h.state.render_dirty();
    }

    #[test]
    fn a_bell_rings_each_attached_client_once_per_render() {
        let (mut h, mut rxs) = ringing("");
        ring(&mut h, P0, 2);
        assert_eq!(bells(&mut rxs), [1, 1]);
        h.state.render_dirty();
        assert_eq!(bells(&mut rxs), [0, 0], "rung once");
        assert_eq!(h.shown(1), None, "visual-bell is off");
    }

    #[test]
    fn a_thousand_bells_are_one_bell_per_client_per_render() {
        let (mut h, mut rxs) = ringing("");
        for _ in 0..10 {
            h.state.pane_output(P0, &[0x07; 100]);
            h.state.pane_output(P1, &[0x07; 100]);
        }
        h.state.render_dirty();
        assert_eq!(bells(&mut rxs), [1, 1]);
    }

    #[test]
    fn visual_bell_on_shows_a_message_instead() {
        let (mut h, mut rxs) = ringing("visual-bell = \"on\"");
        ring(&mut h, P0, 1);
        assert_eq!(bells(&mut rxs), [0, 0]);
        assert_eq!(h.shown(1).as_deref(), Some("Bell in current window"));
        assert_eq!(h.shown(2).as_deref(), Some("Bell in current window"));
        ring(&mut h, P1, 1);
        assert_eq!(h.shown(1).as_deref(), Some("Bell in window 1"));
        h.state.pane_output(P1, b"\x07");
        ring(&mut h, P0, 1);
        assert_eq!(h.shown(1).as_deref(), Some("Bell in current window"));
        let (mut h, mut rxs) = ringing("visual-bell = \"both\"");
        ring(&mut h, P1, 1);
        assert_eq!(bells(&mut rxs), [1, 1]);
        assert_eq!(h.shown(2).as_deref(), Some("Bell in window 1"));
    }

    #[test]
    fn visual_bell_shows_the_configured_type_of_message() {
        const BELL: &str = "Bell in current window";
        for (kind, boxes, line) in [("box", vec![BELL], None), ("line", vec![], Some(BELL))] {
            let options = format!("visual-bell = \"on\"\nmessage.type = \"{kind}\"");
            let (mut h, _rxs) = ringing(&options);
            ring(&mut h, P0, 1);
            assert_eq!(h.state.notices_on(ClientId(1)), boxes, "{kind}");
            assert_eq!(row_message(&h).as_deref(), line, "{kind}");
            assert!(h.state.next_deadline().is_some(), "display-time applies");
            h.input(1, b"x");
            assert_eq!(h.typed(0), [b"x".to_vec()], "{kind}: takes no input");
        }
    }

    #[test]
    fn bell_action_filters_by_the_active_window() {
        let table = [
            ("any", [1, 1]),
            ("none", [0, 0]),
            ("current", [1, 0]),
            ("other", [0, 1]),
        ];
        for (action, rings) in table {
            let (mut h, mut rxs) = ringing(&format!("bell-action = \"{action}\""));
            let rang = [P0, P1].map(|pane| {
                ring(&mut h, pane, 1);
                bells(&mut rxs)[0]
            });
            assert_eq!(
                rang, rings,
                "{action}: the active window, then the hidden one"
            );
        }
    }

    #[test]
    fn a_client_that_takes_nothing_holds_one_bell_and_room_for_more() {
        let (mut h, _rxs) = ringing("");
        let (tx, mut rx) = outbox::channel(4);
        h.state.add_client(ClientId(3), tx, Size::new(80, 24));
        h.attach(3, Some("a")).unwrap();
        for _ in 0..200 {
            ring(&mut h, P0, 1);
        }
        let later = ServerMessage::Error {
            message: "later".to_owned(),
        };
        h.state.send_to(ClientId(3), later.clone());
        let queued: Vec<_> = drain(&mut rx)
            .into_iter()
            .filter(|m| !matches!(m, ServerMessage::Frame(_)))
            .collect();
        assert_eq!(queued, [ServerMessage::Bell, later]);
    }

    #[test]
    fn a_bell_in_a_session_nobody_views_is_dropped() {
        let (mut h, mut rxs) = ringing("");
        h.create(Some("b"));
        ring(&mut h, P2, 1);
        assert_eq!(bells(&mut rxs), [0, 0]);
        h.attach(2, Some("b")).unwrap();
        h.state.render_dirty();
        assert_eq!(bells(&mut rxs), [0, 0], "not kept for a later viewer");
    }
}
