//! What the event loop needs from the state besides `dispatch`: decoding
//! client keys, holding synchronized updates and delivering frames.
//!
//! Nothing here waits. Client outboxes never make the state wait (see
//! `outbox`), and pane input and sizes go through channels whose senders
//! never wait, so one stalled peer can never stall the server.

use std::time::Duration;

use flummux_protocol::{DetachReason, ServerMessage, TermModes};

use super::State;
use crate::model::{Cause, ClientId, Focus, Highlight, HostModesSent, PaneId, SessionId, WindowId};
use crate::outbox::{Delivery, OutboxSender};
use crate::render::{PULSE_TICKS, Ripple, TICK_MS};
use crate::screen::{MouseReport, PaneModes};

mod deadlines;
mod frames;
mod input;
mod switch;
mod titles;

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
    offer_as(client, tx, msg, false)
}

/// Like [`offer`], marking `msg` as the answer to a counted request
/// ([`crate::outbox::is_answered`]) if `answer`.
fn offer_as(client: ClientId, tx: &OutboxSender, msg: ServerMessage, answer: bool) -> Delivery {
    // Owed host modes and titles are offered again on every pass, so a full
    // outbox would be logged on every one. A host modes caller logs when the
    // client starts falling behind.
    let quiet = matches!(
        msg,
        ServerMessage::HostModes { .. } | ServerMessage::Title { .. }
    );
    let delivery = if answer {
        tx.send_answer(msg)
    } else {
        tx.send(msg)
    };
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
        self.deliver(client, msg, false);
    }

    /// Queues `msg`, the one answer to a `ClientMessage::Command` from
    /// `client`, without waiting. Every such command must be answered
    /// through here, whatever the answer: the connection reads the client's
    /// next request only once it is settled.
    pub(crate) fn answer(&self, client: ClientId, msg: ServerMessage) {
        self.deliver(client, msg, true);
    }

    /// Queues `msg` for `client`, as an answer to a counted request if
    /// `answer`.
    fn deliver(&self, client: ClientId, msg: ServerMessage, answer: bool) {
        if let Some(entry) = self.clients.get(&client) {
            offer_as(client, &entry.tx, msg, answer);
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
        Some(self.pane(pane)?.screen.pane_modes())
    }

    /// Tells `client` which reporting modes its terminal should have on. If
    /// its outbox is full they are owed, and offered again on every render
    /// pass until they fit. A client told to report the mouse or its focus
    /// has its input decoded for those reports from then on. That a terminal
    /// has focus is forgotten when it is told not to report it, since nothing
    /// would say that it lost it; that it has none is kept.
    pub(crate) fn send_host_modes(&mut self, client: ClientId) {
        let mouse = self.host_mouse(client);
        let focus_events = self.host_reports_focus();
        let msg = ServerMessage::HostModes {
            mouse,
            focus_events,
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
            if mouse != MouseReport::Off {
                entry.keys.expect_mouse();
            }
            if focus_events {
                entry.keys.expect_focus();
            } else if entry.host_focused == Some(true) {
                entry.host_focused = None;
            }
            HostModesSent::Current {
                mouse,
                focus_events,
            }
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

    /// Whether `client`'s screen has a place for `pane`: the session `client`
    /// is attached to [shows](crate::model::Session::shows) it. What is drawn
    /// over the panes, and a client too small to show the whole window, do
    /// not count.
    pub(crate) fn has_on_show(&self, client: ClientId, pane: PaneId) -> bool {
        let attached = self.clients.get(&client).and_then(|entry| entry.attached);
        attached
            .and_then(|session| self.sessions.get(&session))
            .is_some_and(|session| session.shows(pane))
    }

    /// The clients attached to `session`, in id order. Agents are never
    /// attached, so are never listed.
    pub(crate) fn clients_attached_to(&self, session: SessionId) -> Vec<ClientId> {
        let mut ids: Vec<ClientId> = self
            .clients
            .iter()
            .filter(|(_, entry)| entry.attached == Some(session))
            .map(|(&id, _)| id)
            .collect();
        ids.sort_unstable();
        ids
    }

    /// The client a command line acts on: of those attached to `session`, the
    /// one used most recently.
    pub(crate) fn latest_client_of(&self, session: SessionId) -> Option<ClientId> {
        self.latest_client(|attached| attached == session)
    }

    /// The attached client used most recently, among those whose session
    /// `wanted` accepts: the one with the latest use stamp, the higher id on
    /// a tie.
    pub(super) fn latest_client(&self, wanted: impl Fn(SessionId) -> bool) -> Option<ClientId> {
        self.clients
            .iter()
            .filter(|(_, entry)| entry.attached.is_some_and(&wanted))
            .max_by_key(|(id, entry)| (entry.touched, **id))
            .map(|(id, _)| *id)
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

    /// The session that holds `window`, if it exists.
    pub(crate) fn session_of_window(&self, window: WindowId) -> Option<SessionId> {
        self.window_in_session(window)
            .map(|(session, _)| session.id)
    }

    /// Where a command aimed at no pane runs: the active pane of the active
    /// window of the session a person created or attached to last.
    pub(crate) fn default_focus(&self) -> Option<Focus> {
        let session = self.sessions.get(self.usage.last()?)?;
        let window = session.active_window()?;
        Some(Focus {
            session: session.id,
            window: window.id,
            pane: window.active,
        })
    }

    /// Ends `session` because nothing in it is left running, it was killed
    /// or no client shows it under `destroy-unattached`, telling its clients
    /// why first. Dropping its panes hangs up their processes.
    pub(super) fn end_session(&mut self, session: SessionId) {
        // `remove_session` forgets the attachments, so notify before it.
        self.notify_detached(Some(session), &DetachReason::SessionExited);
        self.remove_session(session);
    }

    /// Tells every attached client the server is going away.
    pub(crate) fn notify_shutdown(&mut self) {
        self.notify_detached(None, &DetachReason::ServerExiting);
    }

    /// Sends `Detached { reason }` to the clients attached to `session`, or
    /// to every attached client when `session` is `None`.
    fn notify_detached(&mut self, session: Option<SessionId>, reason: &DetachReason) {
        let attached: Vec<ClientId> = self
            .clients
            .iter()
            .filter(|(_, c)| c.attached.is_some() && session.is_none_or(|s| c.attached == Some(s)))
            .map(|(&id, _)| id)
            .collect();
        for id in attached {
            self.send_detached(id, reason.clone());
        }
    }

    /// Tells `client` its attachment ended. The server already considers the
    /// client detached, so a client that missed this would wait for frames
    /// that never come, with no pane to type into: it goes through
    /// [`Self::send_or_drop`].
    pub(super) fn send_detached(&mut self, client: ClientId, reason: DetachReason) {
        self.send_or_drop(client, ServerMessage::Detached { reason });
    }

    /// Queues `msg`, which `client` must not miss, or drops the client if it
    /// cannot be queued, which closes its connection. For messages whose loss
    /// would leave the client waiting for good: a `Detached` (see
    /// [`Self::send_detached`]) or an agent's `AgentReply`, which the agent
    /// waits for by id. Dropping the client tells it as much, since its
    /// connection closes. Other replies (`Error`, `Attached`, ...) leave the
    /// client in a state it can recover from, so they stay best effort.
    pub(super) fn send_or_drop(&mut self, client: ClientId, msg: ServerMessage) {
        self.queue_or_drop(client, msg, false);
    }

    /// Like [`Self::send_or_drop`], for the one answer to a request
    /// [`crate::outbox::is_answered`] counts: it is settled once taken, or
    /// at once if it is refused.
    pub(super) fn answer_or_drop(&mut self, client: ClientId, msg: ServerMessage) {
        self.queue_or_drop(client, msg, true);
    }

    /// Queues `msg` for `client`, as an answer if `answer`, or drops the
    /// client if it cannot be queued.
    fn queue_or_drop(&mut self, client: ClientId, msg: ServerMessage, answer: bool) {
        let Some(entry) = self.clients.get(&client) else {
            return;
        };
        if offer_as(client, &entry.tx, msg, answer) != Delivery::Sent {
            self.gone.push(client);
        }
    }

    /// Starts `pane`'s highlight pulse again, or for the first time. A pane
    /// no agent owns returns to its plain border when the pulse ends.
    pub(crate) fn restart_pulse(&mut self, pane: PaneId) {
        self.start_mark(pane, Cause::Activity, PULSE_TICKS);
    }

    /// Starts the highlight that marks `cause` on `pane` for `ticks` ticks,
    /// replacing the one of that cause that ran.
    pub(crate) fn start_mark(&mut self, pane: PaneId, cause: Cause, ticks: u64) {
        let Some(loc) = self.locate(pane) else {
            tracing::debug!(%pane, "pulse for an unknown pane dropped");
            return;
        };
        let mark = self.new_mark(ticks);
        if let Some(target) = self.pane_mut(pane) {
            match cause {
                Cause::Activity => target.highlight = Some(mark),
                Cause::Asked => target.asked = Some(mark),
            }
        }
        if self
            .sessions
            .get(&loc.session)
            .is_some_and(|session| session.shows(pane))
        {
            self.mark_dirty(loc.session);
        }
    }

    /// A highlight that starts now and pulses for `ticks` ticks, or for as
    /// long as they should take if some of them never come.
    pub(super) fn new_mark(&self, ticks: u64) -> Highlight {
        Highlight {
            started: self.tick,
            ticks,
            expires: Some(self.clock.now() + Duration::from_millis(ticks * TICK_MS)),
        }
    }

    /// Counts one tick, marking for redraw every session that shows a
    /// highlight the tick moves, including one it ends.
    pub(crate) fn tick(&mut self) {
        let moved: Vec<SessionId> = self.pulsing_sessions().collect();
        self.tick += 1;
        for session in moved {
            self.mark_dirty(session);
        }
    }

    /// Whether the state needs ticks: some session shows a highlight that
    /// ticks move.
    pub(crate) fn is_animating(&self) -> bool {
        self.pulsing_sessions().next().is_some()
    }

    /// The sessions that show a highlight that ticks move (see
    /// [`Window::pulses`](crate::model::Window::pulses)).
    fn pulsing_sessions(&self) -> impl Iterator<Item = SessionId> + '_ {
        let inward = self.config.look.pulse.ripple.is_some_and(Ripple::inward);
        self.sessions
            .values()
            .filter(move |session| {
                session
                    .active_window()
                    .is_some_and(|window| window.pulses(self.tick, inward))
            })
            .map(|session| session.id)
    }
}

#[cfg(test)]
mod tests {
    use flummux_protocol::{Attrs, Color};

    use flummux_config::InputMode;
    use flummux_protocol::Size;

    use super::super::harness::{
        Command, Harness, INPUT_BACKLOG, P0, P1, Policy, WindowId, agent, human, type_into,
    };
    use super::*;
    use crate::command::{Axis, CommandError, CommandKind, WindowTarget};
    use crate::outbox::OutboxReceiver;
    use crate::render::{Cue, Pulse, PulseOptions};
    use crate::testing::config_from;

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

    /// Client 1 viewing session `$0` of a server that lets agents type
    /// into any pane, with an input queue of `backlog_bytes`.
    fn viewing_any_input(backlog_bytes: usize) -> (Harness, OutboxReceiver) {
        let policy = Policy::with_dangerous([], InputMode::Any);
        Harness::viewing_under(policy, backlog_bytes, Size::new(80, 24))
    }

    /// The pulse `age` ticks after a highlight began.
    fn pulse_at(age: u64) -> Pulse {
        Pulse {
            options: PulseOptions::default(),
            age,
            length: PULSE_TICKS,
            cue: Cue::Mark,
        }
    }

    #[test]
    fn ticks_pulse_a_highlight_then_settle() {
        let (mut h, _rx) = Harness::viewing_agent_split();
        assert!(h.take_dirty(0), "a new agent pane is drawn");
        assert_eq!(h.border(P1), Some(pulse_at(0)));
        for age in 1..=PULSE_TICKS {
            assert!(h.state.is_animating(), "still pulsing before tick {age}");
            h.state.tick();
            assert!(h.take_dirty(0), "tick {age} redraws the pulse");
            assert_eq!(h.border(P1), Some(pulse_at(age)), "age {age}");
            assert_eq!(h.border(P0), None);
        }
        assert!(!h.state.is_animating(), "the pulse ends after PULSE_TICKS");
        h.state.tick();
        assert!(!h.take_dirty(0), "a steady highlight needs no redraw");
        h.assert_agent_mark_steady(P1);
    }

    #[test]
    fn an_agents_typing_pulses_a_persons_pane_then_ends() {
        let (mut h, _rx) = viewing_any_input(INPUT_BACKLOG);
        h.split(0, Axis::LeftRight, false);
        h.take_dirty(0);
        h.run(agent(1), type_into(1)).unwrap();
        assert_eq!(h.border(P1), Some(pulse_at(0)));
        for _ in 0..PULSE_TICKS {
            h.take_dirty(0);
            h.state.tick();
        }
        assert_eq!(h.border(P1), None);
        assert!(h.take_dirty(0), "the tick that ends the pulse is drawn");
        assert!(!h.state.is_animating());
    }

    #[test]
    fn an_agents_typing_restarts_the_pulse_on_its_own_pane() {
        let (mut h, _rx) = Harness::viewing_agent_split();
        h.ticks(PULSE_TICKS + 3);
        h.run(agent(7), type_into(1)).unwrap();
        assert_eq!(h.border(P1), Some(pulse_at(0)));
        h.ticks(PULSE_TICKS);
        let steady = h.border(P1).expect("an agent's pane keeps its mark");
        assert_eq!(steady, pulse_at(PULSE_TICKS));
    }

    #[test]
    fn a_persons_typing_marks_nothing() {
        let (mut h, _rx) = Harness::viewing_pair();
        h.run(human(1), type_into(0)).unwrap();
        h.assert_unmarked(P0);
    }

    #[test]
    fn refused_typing_marks_nothing() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let Err(CommandError::Denied(denied)) = h.run(agent(1), type_into(0)) else {
            panic!("typing into a person's pane was not denied");
        };
        assert_eq!(denied.kind, CommandKind::SendInput);
        assert_eq!(denied.kind.to_string(), "pane.input");
        h.assert_unmarked(P0);
    }

    #[test]
    fn typing_refused_as_busy_marks_nothing() {
        let (mut h, _rx) = viewing_any_input(1);
        h.run(human(1), type_into(0)).unwrap();
        assert!(matches!(
            h.run(agent(1), type_into(0)),
            Err(CommandError::PaneBusy(P0))
        ));
        h.assert_unmarked(P0);
    }

    #[test]
    fn no_pulse_effects_keep_the_mark_steady_for_the_same_time() {
        let config =
            config_from("[agents]\ninput = \"any\"\n[options]\npane-highlight-pulse = []\n");
        let (mut h, _rx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24));
        h.split(0, Axis::LeftRight, false);
        h.run(agent(1), type_into(1)).unwrap();
        for age in 0..PULSE_TICKS {
            assert_eq!(
                h.steady_mark(P1),
                (Color::Indexed(3), Attrs::EMPTY),
                "age {age}"
            );
            h.state.tick();
        }
        assert_eq!(h.border(P1), None);
    }

    #[test]
    fn rehighlighting_restarts_the_pulse() {
        let (mut h, _rx) = Harness::viewing_pair();
        h.state.restart_pulse(P1);
        for _ in 1..PULSE_TICKS {
            h.state.tick();
        }
        h.state.restart_pulse(P1);
        assert_eq!(h.border(P1), Some(pulse_at(0)));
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
        let (mut h, _rx) = Harness::viewing_pair();
        h.new_window(0, true);
        h.take_dirty(0);
        h.state.restart_pulse(P0);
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

    /// Client 1 viewing `$0`, its panes `%0 | %1` with `%0` zoomed and
    /// nothing waiting to be drawn.
    fn viewing_zoomed_pair() -> (Harness, OutboxReceiver) {
        let (mut h, rx) = Harness::viewing_pair();
        h.zoom();
        h.take_dirty(0);
        (h, rx)
    }

    #[test]
    fn a_pulse_on_a_pane_hidden_by_zoom_draws_nothing() {
        let (mut h, _rx) = viewing_zoomed_pair();
        h.state.restart_pulse(P1);
        h.state.start_mark(P1, Cause::Asked, PULSE_TICKS);
        assert!(!h.state.is_animating(), "it asks for no ticks");
        assert!(!h.take_dirty(0), "its start draws nothing");
        h.state.tick();
        assert!(!h.take_dirty(0), "a tick draws nothing");
    }

    #[test]
    fn a_typing_pulse_with_no_border_to_draw_on_asks_for_no_ticks() {
        for (mut h, _rx) in [Harness::viewing(INPUT_BACKLOG), viewing_zoomed_pair()] {
            h.state.restart_pulse(P0);
            h.take_dirty(0);
            assert!(!h.state.is_animating());
            h.state.tick();
            assert!(!h.take_dirty(0), "a tick draws nothing");
        }
    }

    #[test]
    fn a_typing_pulse_asks_for_no_ticks_once_its_pane_loses_its_border() {
        let zoom = Command::ZoomPane {
            window: WindowId(0),
            pane: None,
        };
        for cmd in [zoom, Command::KillPane { pane: P1 }] {
            let (mut h, _rx) = Harness::viewing_pair();
            h.state.restart_pulse(P0);
            assert!(h.state.is_animating());
            h.run(human(1), cmd).unwrap();
            assert!(!h.state.is_animating());
        }
    }

    #[test]
    fn a_request_keeps_its_ticks_on_a_pane_without_a_border() {
        for (mut h, _rx) in [Harness::viewing(INPUT_BACKLOG), viewing_zoomed_pair()] {
            h.state.start_mark(P0, Cause::Asked, 50);
            assert!(h.take_dirty(0), "its start is drawn");
            assert!(h.state.is_animating());
            h.state.tick();
            assert!(h.take_dirty(0), "each tick is drawn");
            h.state.restart_pulse(P0);
            assert!(h.state.is_animating(), "also under a typing pulse");
        }
    }

    #[test]
    fn unzooming_shows_a_pulse_that_still_runs() {
        let (mut h, _rx) = viewing_zoomed_pair();
        h.state.restart_pulse(P1);
        h.zoom();
        assert!(h.state.is_animating());
        assert_eq!(h.border(P1), Some(pulse_at(0)));
    }

    #[test]
    fn zoomed_view_carries_the_active_panes_highlight() {
        let (mut h, _rx) = Harness::viewing_pair();
        h.state.restart_pulse(P0);
        h.state.tick();
        h.run(
            human(1),
            Command::ZoomPane {
                window: WindowId(0),
                pane: None,
            },
        )
        .unwrap();
        let view = h.state.view(SessionId(0)).unwrap();
        assert_eq!(view.panes[0].border, Some(pulse_at(1)));
    }
}
