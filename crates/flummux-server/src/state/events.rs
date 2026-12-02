//! What the event loop needs from the state besides `dispatch`: feeding pane
//! output into screens, decoding client keys and delivering frames.
//!
//! Nothing here waits. Client outboxes and pane queues are only ever offered
//! messages with `try_send`, so one stalled peer can never stall the server.

use std::collections::HashMap;

use flummux_protocol::{DetachReason, ServerMessage};
use tokio::sync::mpsc::{self, error::TrySendError};

use super::State;
use crate::keys::InputAction;
use crate::model::{ClientEntry, ClientId, PaneId, SessionId};
use crate::pty::PaneRequest;
use crate::render::{compose, diff};
use crate::screen::Snapshot;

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

    /// The pane of the session `client` is attached to.
    pub(crate) fn attached_pane(&self, client: ClientId) -> Option<PaneId> {
        let session = self.clients.get(&client)?.attached?;
        self.sessions.get(&session).map(|s| s.pane.id)
    }

    /// Feeds a pane's output to its screen and writes the terminal's replies
    /// (such as cursor position reports) back to the pane.
    pub(crate) fn pane_output(&mut self, pane: PaneId, bytes: &[u8]) {
        let Some(session) = self.sessions.values_mut().find(|s| s.pane.id == pane) else {
            // Output can race the session's removal; there is nothing to draw.
            tracing::debug!(%pane, "output from an unknown pane dropped");
            return;
        };
        let replies = session.pane.screen.feed(bytes);
        session.dirty = true;
        if replies.is_empty() {
            return;
        }
        match session.pane.handle.tx.try_send(PaneRequest::Write(replies)) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => {
                tracing::warn!(%pane, "pane queue full; terminal reply dropped");
            }
            Err(TrySendError::Closed(_)) => {
                tracing::debug!(%pane, "pane is gone; terminal reply dropped");
            }
        }
    }

    /// Ends the session that owns `pane`, telling its clients why first.
    /// Returns whether a session was removed.
    pub(crate) fn pane_exited(&mut self, pane: PaneId) -> bool {
        let Some(session) = self.session_for_pane(pane) else {
            tracing::debug!(%pane, "exit of an unknown pane ignored");
            return false;
        };
        // `remove_session` forgets the attachments, so notify before it.
        self.notify_detached(Some(session), DetachReason::SessionExited);
        self.remove_session(session);
        true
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

    /// One round of frames for every client that needs one.
    fn render_pass(&mut self) {
        // One snapshot per session per pass, shared by all its viewers.
        let mut snapshots: HashMap<SessionId, Snapshot> = HashMap::new();
        for (&id, client) in &mut self.clients {
            let Some(session) = client.attached.and_then(|s| self.sessions.get(&s)) else {
                continue;
            };
            if !session.dirty && !client.needs_full {
                continue;
            }
            let snapshot = snapshots
                .entry(session.id)
                .or_insert_with(|| session.pane.screen.snapshot());
            if send_frame(id, client, snapshot) == Delivery::Closed {
                self.gone.push(id);
            }
        }
        for session in self.sessions.values_mut() {
            session.dirty = false;
        }
    }
}

/// Composes `snapshot` for `client` and offers it the difference from its
/// last frame.
///
/// A frame that does not fit is dropped rather than waited for, and the
/// client's next frame is a full redraw, so a stalled client catches up in
/// one step once it drains instead of replaying everything it missed.
/// `last_frame` stays as it was because the client never saw the new one.
fn send_frame(id: ClientId, client: &mut ClientEntry, snapshot: &Snapshot) -> Delivery {
    let grid = compose(client.size, snapshot);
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
