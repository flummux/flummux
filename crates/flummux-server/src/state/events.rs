//! What the event loop needs from the state besides `dispatch`: decoding
//! client keys, holding synchronized updates and delivering frames.
//!
//! Nothing here waits. Client outboxes never make the state wait (see
//! `outbox`), and pane input and sizes go through channels whose senders
//! never wait, so one stalled peer can never stall the server.

use std::time::Duration;

use flummux_protocol::{DetachReason, ServerMessage, TermModes};

use super::State;
use crate::model::{ClientEntry, ClientId, Focus, Highlight, HostModesSent, PaneId, SessionId};
use crate::outbox::{Delivery, OutboxSender};
use crate::render::PULSE_TICKS;
use crate::screen::PaneModes;

mod deadlines;
mod frames;
mod input;

/// How long a synchronized update may hold its pane's frames. The release
/// is acted on within one step of the state task after that, or once the
/// render under way ends, and drawn by the render that follows (see the
/// event loop's `drain_queued`).
pub(crate) const SYNC_TIMEOUT: Duration = Duration::from_millis(150);
/// The longest queued messages may hold back a frame: the state renders at
/// least this often while messages keep arriving.
pub(crate) const MAX_FRAME_GAP: Duration = Duration::from_millis(16);

/// Queues `msg`, which is not a frame, for `client` without waiting,
/// logging anything that fails.
pub(super) fn offer(client: ClientId, tx: &OutboxSender, msg: ServerMessage) -> Delivery {
    // Owed host modes are offered again on every pass; their caller logs
    // only when the client starts falling behind, so they are not logged
    // here.
    let quiet = matches!(msg, ServerMessage::HostModes { .. });
    let delivery = tx.send(msg);
    match delivery {
        Delivery::Sent => {}
        Delivery::Full => {
            if !quiet {
                tracing::warn!(%client, "client outbox full; message dropped");
            }
        }
        // Normal on disconnect: the connection task reports it separately.
        Delivery::Closed => tracing::debug!(%client, "client already disconnected"),
    }
    delivery
}

impl State {
    /// Whether `client` is registered.
    pub(crate) fn has_client(&self, client: ClientId) -> bool {
        self.clients.contains_key(&client)
    }

    /// Queues `msg` for `client` without waiting. Unknown clients and full or
    /// closed outboxes are logged, never errors: a reply is best effort.
    pub(crate) fn send_to(&self, client: ClientId, msg: ServerMessage) {
        if let Some(entry) = self.clients.get(&client) {
            offer(client, &entry.tx, msg);
        } else {
            tracing::debug!(%client, "reply for an unknown client dropped");
        }
    }

    /// The terminal modes of `pane`'s screen, if it exists.
    pub(crate) fn pane_modes(&self, pane: PaneId) -> Option<TermModes> {
        self.pane_input_modes(pane).map(|modes| modes.term)
    }

    /// What the program in `pane` asked of its terminal, if it exists.
    pub(crate) fn pane_input_modes(&self, pane: PaneId) -> Option<PaneModes> {
        let loc = self.locate(pane)?;
        let window = self.sessions.get(&loc.session)?.windows.get(&loc.window)?;
        Some(window.panes.get(&pane)?.screen.pane_modes())
    }

    /// Tells `client` which reporting modes its terminal should have on. If
    /// its outbox is full they are owed, and offered again on every render
    /// pass until they fit.
    pub(crate) fn send_host_modes(&mut self, client: ClientId) {
        let motion = self.wants_host_motion(client);
        let msg = ServerMessage::HostModes {
            mouse: self.config.keys.mouse(),
            focus_events: self.config.keys.focus_events(),
            motion,
        };
        let Some(entry) = self.clients.get_mut(&client) else {
            tracing::debug!(%client, "host modes for an unknown client dropped");
            return;
        };
        entry.host_modes = if offer(client, &entry.tx, msg) == Delivery::Full {
            if entry.host_modes != HostModesSent::Owed {
                tracing::warn!(%client, "client outbox full; host modes owed");
            }
            HostModesSent::Owed
        } else {
            HostModesSent::Current { motion }
        };
    }

    /// Where `client`'s keystrokes go: the active pane of the active window
    /// of the session it is attached to.
    pub(crate) fn focus(&self, client: ClientId) -> Option<Focus> {
        let session = self.sessions.get(&self.clients.get(&client)?.attached?)?;
        let window = session.active_window()?;
        Some(Focus {
            session: session.id,
            window: window.id,
            pane: window.active,
        })
    }

    /// The client attached to `session` that connected last, which is where
    /// a command line's messages are shown.
    pub(crate) fn latest_client_of(&self, session: SessionId) -> Option<ClientId> {
        let attached = |entry: &ClientEntry| entry.attached == Some(session);
        let mut ids: Vec<_> = self
            .clients
            .iter()
            .filter(|(_, entry)| attached(entry))
            .map(|(id, _)| *id)
            .collect();
        ids.sort_unstable();
        ids.pop()
    }

    /// Where a command aimed at `pane` runs: its window, and the session that
    /// holds it, whichever clients are looking at them.
    pub(crate) fn focus_of_pane(&self, pane: PaneId) -> Option<Focus> {
        let loc = self.locate(pane)?;
        Some(Focus {
            session: loc.session,
            window: loc.window,
            pane,
        })
    }

    /// Where a command aimed at no pane runs: the active pane of the active
    /// window of the most recently used session.
    pub(crate) fn default_focus(&self) -> Option<Focus> {
        let session = self.sessions.get(self.usage.last()?)?;
        let window = session.active_window()?;
        Some(Focus {
            session: session.id,
            window: window.id,
            pane: window.active,
        })
    }

    /// Ends `session` because nothing in it is left running, telling its
    /// clients why first.
    pub(super) fn end_session(&mut self, session: SessionId) {
        // `remove_session` forgets the attachments, so notify before it.
        self.notify_detached(Some(session), DetachReason::SessionExited);
        self.remove_session(session);
    }

    /// Tells every attached client the server is going away.
    pub(crate) fn notify_shutdown(&mut self) {
        self.notify_detached(None, DetachReason::ServerExiting);
    }

    /// Sends `Detached { reason }` to the clients attached to `session`, or
    /// to every attached client when `session` is `None`.
    fn notify_detached(&mut self, session: Option<SessionId>, reason: DetachReason) {
        let attached: Vec<ClientId> = self
            .clients
            .iter()
            .filter(|(_, c)| c.attached.is_some() && session.is_none_or(|s| c.attached == Some(s)))
            .map(|(&id, _)| id)
            .collect();
        for id in attached {
            self.send_detached(id, reason);
        }
    }

    /// Tells `client` its attachment ended. Unlike other replies this must
    /// not be lost: the server already considers the client detached, so a
    /// client that missed it would wait for frames that never come, with no
    /// pane to type into. If it cannot be queued the client is dropped
    /// instead, which closes its connection and tells it the same thing.
    /// Other replies (`Error`, `Attached`, ...) leave the client in a state it
    /// can recover from, so they stay best effort.
    pub(super) fn send_detached(&mut self, client: ClientId, reason: DetachReason) {
        let Some(entry) = self.clients.get(&client) else {
            return;
        };
        if offer(client, &entry.tx, ServerMessage::Detached { reason }) != Delivery::Sent {
            self.gone.push(client);
        }
    }

    /// Highlights `pane`'s borders, restarting the pulse if it already was,
    /// or clears its highlight.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "set by pane triggers such as the bell, which come in a later milestone"
        )
    )]
    pub(crate) fn set_highlight(&mut self, pane: PaneId, on: bool) {
        let Some(loc) = self.locate(pane) else {
            tracing::debug!(%pane, "highlight for an unknown pane dropped");
            return;
        };
        let highlight = on.then_some(Highlight { started: self.tick });
        if let Some(target) = self.pane_mut(pane) {
            target.highlight = highlight;
        }
        if self.sessions.get(&loc.session).map(|s| s.active) == Some(loc.window) {
            self.mark_dirty(loc.session);
        }
    }

    /// Counts one tick, marking for redraw every session whose pulse it
    /// moves on: those still pulsing before it, including the ones it turns
    /// steady.
    pub(crate) fn tick(&mut self) {
        let moved: Vec<SessionId> = self.pulsing_sessions().collect();
        self.tick += 1;
        for session in moved {
            self.mark_dirty(session);
        }
    }

    /// Whether the state needs ticks: a highlight pulses in some session's
    /// visible window.
    pub(crate) fn is_animating(&self) -> bool {
        self.pulsing_sessions().next().is_some()
    }

    /// The sessions whose visible window has a highlight still pulsing.
    fn pulsing_sessions(&self) -> impl Iterator<Item = SessionId> + '_ {
        self.sessions
            .values()
            .filter(|session| {
                session.active_window().is_some_and(|window| {
                    window
                        .panes
                        .values()
                        .filter_map(|pane| pane.highlight)
                        .any(|highlight| highlight.age(self.tick) < PULSE_TICKS)
                })
            })
            .map(|session| session.id)
    }
}

#[cfg(test)]
mod tests {
    use flummux_protocol::{Attrs, Color};

    use super::super::harness::{Command, Harness, INPUT_BACKLOG, P0, P1, WindowId, human};
    use super::*;
    use crate::command::{Axis, WindowTarget};
    use crate::outbox::OutboxReceiver;
    use crate::render::{BorderStyle, Pulse, PulseOptions};

    #[test]
    fn focus_is_the_attached_sessions_active_pane() {
        let mut h = Harness::safe();
        h.create(Some("a"));
        h.create(Some("b"));
        assert_eq!(h.state.focus(ClientId(1)), None);
        let _rx = h.client(1, 80, 24);
        assert_eq!(h.state.focus(ClientId(1)), None);
        h.attach(1, Some("b")).unwrap();
        let focus = Focus {
            session: SessionId(1),
            window: WindowId(1),
            pane: PaneId(1),
        };
        assert_eq!(h.state.focus(ClientId(1)), Some(focus));
    }

    /// Client 1 viewing session `$0` split into `%0 | %1`, with `%0`
    /// active and nothing waiting to be drawn.
    fn split_pair() -> (Harness, OutboxReceiver) {
        let (mut h, rx) = Harness::viewing_split(&[(0, Axis::LeftRight, false)]);
        h.take_dirty(0);
        (h, rx)
    }

    /// The pulse `pane`'s border is drawn with in session `$0`'s view.
    fn border(h: &Harness, pane: PaneId) -> Option<Pulse> {
        let view = h.state.view(SessionId(0)).unwrap();
        let rects = h.window_of(0).visible_rects();
        let index = rects.iter().position(|(id, _)| *id == pane).unwrap();
        view.panes[index].border
    }

    /// The pulse `age` ticks after a highlight began.
    fn pulse_at(age: u64) -> Pulse {
        Pulse {
            options: PulseOptions::default(),
            age,
        }
    }

    #[test]
    fn ticks_pulse_a_highlight_then_settle() {
        let (mut h, _rx) = split_pair();
        for _ in 0..7 {
            h.state.tick();
        }
        assert!(
            !h.take_dirty(0),
            "ticks with nothing highlighted draw nothing"
        );
        h.state.set_highlight(P1, true);
        assert!(h.take_dirty(0), "a new highlight is drawn");
        assert_eq!(border(&h, P1), Some(pulse_at(0)));
        for age in 1..=PULSE_TICKS {
            assert!(h.state.is_animating(), "still pulsing before tick {age}");
            h.state.tick();
            assert!(h.take_dirty(0), "tick {age} redraws the pulse");
            assert_eq!(border(&h, P1), Some(pulse_at(age)), "age {age}");
            assert_eq!(border(&h, P0), None);
        }
        assert!(!h.state.is_animating(), "the pulse ends after PULSE_TICKS");
        h.state.tick();
        assert!(!h.take_dirty(0), "a steady highlight needs no redraw");
        let steady = border(&h, P1).unwrap().style(BorderStyle::PLAIN);
        assert_eq!((steady.fg, steady.attrs), (Color::Indexed(3), Attrs::EMPTY));
    }

    #[test]
    fn rehighlighting_restarts_the_pulse() {
        let (mut h, _rx) = split_pair();
        h.state.set_highlight(P1, true);
        for _ in 1..PULSE_TICKS {
            h.state.tick();
        }
        h.state.set_highlight(P1, true);
        assert_eq!(border(&h, P1), Some(pulse_at(0)));
        for _ in 1..PULSE_TICKS {
            h.state.tick();
        }
        assert!(
            h.state.is_animating(),
            "the restarted pulse runs its full time"
        );
        h.state.tick();
        assert!(!h.state.is_animating());
    }

    #[test]
    fn highlight_in_a_hidden_window_does_not_animate() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.new_window(0, true);
        h.take_dirty(0);
        h.state.set_highlight(P0, true);
        assert!(!h.state.is_animating());
        assert!(!h.take_dirty(0), "a hidden highlight draws nothing");
        h.state.tick();
        assert!(!h.take_dirty(0), "a hidden pulse draws nothing");
        let back = Command::SelectWindow {
            session: SessionId(0),
            target: WindowTarget::Last,
        };
        h.run(human(1), back).unwrap();
        assert!(h.state.is_animating(), "it pulses once its window is shown");
    }

    #[test]
    fn clearing_a_highlight_restores_plain_borders() {
        let (mut h, _rx) = split_pair();
        h.state.set_highlight(PaneId(99), true);
        h.state.set_highlight(P1, true);
        for _ in 0..3 {
            h.state.tick();
        }
        h.take_dirty(0);
        h.state.set_highlight(P1, false);
        assert!(h.take_dirty(0), "clearing a highlight is drawn");
        assert!(!h.state.is_animating());
        let view = h.state.view(SessionId(0)).unwrap();
        assert!(view.panes.iter().all(|pane| pane.border.is_none()));
        h.state.tick();
        assert!(!h.take_dirty(0));
    }

    #[test]
    fn zoomed_view_carries_the_active_panes_highlight() {
        let (mut h, _rx) = split_pair();
        h.state.set_highlight(P0, true);
        h.state.tick();
        h.run(
            human(1),
            Command::ZoomPane {
                window: WindowId(0),
            },
        )
        .unwrap();
        let view = h.state.view(SessionId(0)).unwrap();
        assert_eq!(view.panes[0].border, Some(pulse_at(1)));
    }
}
