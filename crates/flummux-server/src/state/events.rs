//! What the event loop needs from the state besides `dispatch`: feeding pane
//! output into screens, decoding client keys and delivering frames.
//!
//! Nothing here waits. Client outboxes and pane queues are only ever offered
//! messages with `try_send`, so one stalled peer can never stall the server.

use std::collections::HashMap;

use flummux_protocol::{Color, DetachReason, ServerMessage};
use tokio::sync::mpsc::{self, error::TrySendError};

use super::State;
use crate::bindings::Binding;
use crate::keys::{InputAction, Key};
use crate::model::{ClientEntry, ClientId, Focus, Highlight, PaneId, SessionId};
use crate::pty::PaneRequest;
use crate::render::{PULSE_TICKS, PaneView, View, border_style, compose, diff};

/// What became of a message offered to a client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Delivery {
    /// It is queued.
    Sent,
    /// The client is not keeping up; the message was dropped.
    Full,
    /// The client's connection is gone.
    Closed,
}

/// Queues `msg` for `client` without waiting, logging anything that fails.
pub(super) fn offer(
    client: ClientId,
    tx: &mpsc::Sender<ServerMessage>,
    msg: ServerMessage,
) -> Delivery {
    // A stalled client misses a frame on every change; `send_frame` logs
    // only when it starts falling behind, so frames are not logged here.
    let is_frame = matches!(msg, ServerMessage::Frame(_));
    match tx.try_send(msg) {
        Ok(()) => Delivery::Sent,
        Err(TrySendError::Full(_)) => {
            if !is_frame {
                tracing::warn!(%client, "client outbox full; message dropped");
            }
            Delivery::Full
        }
        // Normal on disconnect: the connection task reports it separately.
        Err(TrySendError::Closed(_)) => {
            tracing::debug!(%client, "client already disconnected");
            Delivery::Closed
        }
    }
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

    /// Runs `bytes` through `client`'s prefix decoder. Empty for unknown
    /// clients.
    pub(crate) fn feed_keys(&mut self, client: ClientId, bytes: &[u8]) -> Vec<InputAction> {
        self.clients
            .get_mut(&client)
            .map(|entry| entry.keys.feed(bytes))
            .unwrap_or_default()
    }

    /// What `key`, typed after the prefix, is bound to.
    pub(crate) fn binding(&self, key: Key) -> Option<Binding> {
        self.keys.get(key).copied()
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

    /// Feeds a pane's output to its screen and writes the terminal's replies
    /// (such as cursor position reports) back to the pane. Only output in a
    /// session's active window changes what its clients see.
    pub(crate) fn pane_output(&mut self, pane: PaneId, bytes: &[u8]) {
        let Some(loc) = self.locate(pane) else {
            // Output can race the pane's removal; there is nothing to draw.
            tracing::debug!(%pane, "output from an unknown pane dropped");
            return;
        };
        let Some(session) = self.sessions.get_mut(&loc.session) else {
            return;
        };
        let shown = session.active == loc.window;
        let Some(target) = session
            .windows
            .get_mut(&loc.window)
            .and_then(|w| w.panes.get_mut(&pane))
        else {
            return;
        };
        let replies = target.screen.feed(bytes);
        if shown {
            session.dirty = true;
        }
        if replies.is_empty() {
            return;
        }
        match target.handle.tx.try_send(PaneRequest::Write(replies)) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => {
                tracing::warn!(%pane, "pane queue full; terminal reply dropped");
            }
            Err(TrySendError::Closed(_)) => {
                tracing::debug!(%pane, "pane is gone; terminal reply dropped");
            }
        }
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

    /// Removes the clients marked gone during this event. Removal can mark
    /// a client gone again (detaching it while its outbox is closed), so
    /// marks for clients already removed are discarded afterwards rather
    /// than acted on twice. Returns whether any client was removed.
    fn reap_gone(&mut self) -> bool {
        let gone = std::mem::take(&mut self.gone);
        let mut removed = false;
        for id in gone {
            if self.clients.contains_key(&id) {
                self.remove_client(id);
                removed = true;
            }
        }
        let clients = &self.clients;
        self.gone.retain(|id| clients.contains_key(id));
        removed
    }

    /// Sends a frame to every attached client whose session changed or who
    /// needs a full redraw, then removes the clients found gone during this
    /// event (closed outboxes, undeliverable `Detached`). Returns whether any
    /// were removed.
    pub(crate) fn render_dirty(&mut self) -> bool {
        self.retry_resizes();
        let mut removed = false;
        // Removing a client can resize its session, which marks every other
        // viewer as needing a redraw; render again so that redraw is not left
        // waiting for the next event.
        loop {
            self.render_pass();
            if !self.reap_gone() {
                return removed;
            }
            removed = true;
        }
    }

    /// Offers again every pane resize that found its pane's queue full.
    fn retry_resizes(&mut self) {
        let pending: Vec<SessionId> = self
            .sessions
            .values_mut()
            .filter_map(|s| std::mem::take(&mut s.resize_pending).then_some(s.id))
            .collect();
        for session in pending {
            self.sync_panes(session);
        }
    }

    /// What `session`'s clients see: its active window's panes, laid out,
    /// or only its active pane when the window is zoomed.
    pub(crate) fn view(&self, session: SessionId) -> Option<View> {
        let window = self.sessions.get(&session)?.active_window()?;
        let mut panes = Vec::new();
        let mut active = 0;
        for (id, rect) in window.visible_rects() {
            let Some(pane) = window.panes.get(&id) else {
                continue;
            };
            if id == window.active {
                active = panes.len();
            }
            panes.push(PaneView {
                rect,
                snapshot: pane.screen.snapshot(),
                border: pane.highlight.map(|highlight| {
                    border_style(self.pulse, Color::Default, highlight.age(self.tick))
                }),
            });
        }
        Some(View {
            panes,
            separators: window.visible_separators(),
            active,
        })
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

    /// Whether a highlight pulses in any session's visible window.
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

    /// One round of frames for every client that needs one.
    fn render_pass(&mut self) {
        let wanted: Vec<(ClientId, SessionId)> = self
            .clients
            .iter()
            .filter_map(|(&id, client)| {
                let session = client.attached?;
                let dirty = self.sessions.get(&session)?.dirty;
                (dirty || client.needs_full).then_some((id, session))
            })
            .collect();
        // One view per session per pass, shared by all its viewers.
        let mut views: HashMap<SessionId, Option<View>> = HashMap::new();
        for (id, session) in wanted {
            let view = views.entry(session).or_insert_with(|| self.view(session));
            let (Some(view), Some(client)) = (view.as_ref(), self.clients.get_mut(&id)) else {
                continue;
            };
            if send_frame(id, client, view) == Delivery::Closed {
                self.gone.push(id);
            }
        }
        for session in self.sessions.values_mut() {
            session.dirty = false;
        }
    }
}

/// Composes `view` for `client` and offers it the difference from its
/// last frame.
///
/// A frame that does not fit is dropped rather than waited for, and the
/// client's next frame is a full redraw, so a stalled client catches up in
/// one step once it drains instead of replaying everything it missed.
/// `last_frame` stays as it was because the client never saw the new one.
fn send_frame(id: ClientId, client: &mut ClientEntry, view: &View) -> Delivery {
    let grid = compose(client.size, view);
    let prev = if client.needs_full {
        None
    } else {
        client.last_frame.as_ref()
    };
    let update = diff(prev, &grid);
    let delivery = offer(id, &client.tx, ServerMessage::Frame(update));
    match delivery {
        Delivery::Sent => {
            client.last_frame = Some(grid);
            client.needs_full = false;
        }
        Delivery::Full => {
            if !client.needs_full {
                tracing::warn!(client = %id, "client is not keeping up; frames dropped");
            }
            client.needs_full = true;
        }
        Delivery::Closed => {}
    }
    delivery
}

#[cfg(test)]
mod tests {
    use flummux_protocol::{Attrs, Size};

    use super::super::harness::{Command, Harness, P0, P1, WindowId, human};
    use super::*;
    use crate::command::{Axis, WindowTarget};
    use crate::render::{BorderStyle, PulseOptions};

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

    #[test]
    fn zoomed_view_is_the_active_pane_over_the_whole_window() {
        let (mut h, _rx) =
            Harness::viewing_split(&[(0, Axis::LeftRight, false), (0, Axis::TopBottom, true)]);
        h.state.pane_output(PaneId(2), b"zoomed");
        let zoom = Command::ZoomPane {
            window: WindowId(0),
        };
        h.run(human(1), zoom).unwrap();
        let view = h.state.view(SessionId(0)).unwrap();
        let [shown] = &view.panes[..] else {
            panic!("a zoomed view shows one pane: {:?}", view.panes.len());
        };
        assert_eq!((shown.rect.col, shown.rect.row), (0, 0));
        assert_eq!(shown.rect.size(), Size::new(80, 24));
        assert_eq!(shown.snapshot.cells[0].ch, 'z');
        assert_eq!((view.separators.len(), view.active), (0, 0));
    }

    /// Client 1 viewing session `$0` split into `%0 | %1`, with `%0`
    /// active and nothing waiting to be drawn.
    fn split_pair() -> (Harness, mpsc::Receiver<ServerMessage>) {
        let (mut h, rx) = Harness::viewing_split(&[(0, Axis::LeftRight, false)]);
        h.take_dirty(0);
        (h, rx)
    }

    /// The border style `pane` is drawn with in session `$0`'s view.
    fn border(h: &Harness, pane: PaneId) -> Option<BorderStyle> {
        let view = h.state.view(SessionId(0)).unwrap();
        let rects = h.window_of(0).visible_rects();
        let index = rects.iter().position(|(id, _)| *id == pane).unwrap();
        view.panes[index].border
    }

    /// The pulse's style `age` ticks after a highlight began.
    fn pulse_at(age: u64) -> BorderStyle {
        border_style(PulseOptions::default(), Color::Default, age)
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
        let steady = border(&h, P1).unwrap();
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
        let (mut h, _rx) = Harness::viewing(16);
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
