//! What the event loop needs from the state besides `dispatch`: feeding pane
//! output into screens, decoding client keys and delivering frames.
//!
//! Nothing here waits. Client outboxes and pane queues are only ever offered
//! messages with `try_send`, so one stalled peer can never stall the server.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use flummux_config::Table;
use flummux_protocol::{DetachReason, ServerMessage, TermModes};
use tokio::sync::mpsc::{self, error::TrySendError};

use super::State;
use crate::bindings::{Binding, Bound};
use crate::command::{CommandError, Outcome};
use crate::keys::{InputAction, Key};
use crate::model::{ClientEntry, ClientId, Focus, Highlight, Message, PaneId, SessionId};
use crate::pty::PaneRequest;
use crate::render::{Look, PULSE_TICKS, PaneView, Pulse, View, compose, diff, overlay_message};
use crate::screen::PaneModes;

/// The longest a pane's frames are held during a synchronized update.
pub(crate) const SYNC_TIMEOUT: Duration = Duration::from_millis(150);
/// The longest queued messages may hold back a frame: the state renders at
/// least this often while messages keep arriving.
pub(crate) const MAX_FRAME_GAP: Duration = Duration::from_millis(16);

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
    // A stalled client misses a frame on every change, and owed host modes
    // are offered again on every pass; their callers log only when the
    // client starts falling behind, so they are not logged here.
    let quiet = matches!(
        msg,
        ServerMessage::Frame(_) | ServerMessage::HostModes { .. }
    );
    match tx.try_send(msg) {
        Ok(()) => Delivery::Sent,
        Err(TrySendError::Full(_)) => {
            if !quiet {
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
        let now = self.clock.now();
        let actions = self
            .clients
            .get_mut(&client)
            .map(|entry| entry.keys.feed(bytes, now, &self.config.keys))
            .unwrap_or_default();
        self.clear_message_on_keys(client, &actions);
        actions
    }

    /// Takes `client`'s message down if the decoder just reported a key typed:
    /// the prefix, or an action that is a key or the bytes of one. Host focus
    /// reports and mouse events are not keys.
    pub(super) fn clear_message_on_keys(&mut self, client: ClientId, actions: &[InputAction]) {
        let prefix_pressed = self
            .clients
            .get_mut(&client)
            .is_some_and(|entry| entry.keys.take_prefix_press());
        let typed = actions
            .iter()
            .any(|action| matches!(action, InputAction::Key { .. } | InputAction::Forward(_)));
        if prefix_pressed || typed {
            self.clear_message(client);
        }
    }

    /// Shows `text` on `client`'s bottom row for `display-time`, or until
    /// the client types a key when that is zero, replacing any message
    /// already there.
    pub(super) fn display_message(
        &mut self,
        client: ClientId,
        text: String,
    ) -> Result<Outcome, CommandError> {
        let expiry = self.config.display_time.map(|time| self.clock.now() + time);
        let entry = self
            .clients
            .get_mut(&client)
            .ok_or(CommandError::ClientNotFound(client))?;
        entry.message = Some(Message::new(text, entry.size.cols, expiry));
        self.redraw_message(client);
        Ok(Outcome::MessageShown)
    }

    /// Takes `client`'s message off its screen, if it has one.
    fn clear_message(&mut self, client: ClientId) {
        if let Some(entry) = self.clients.get_mut(&client)
            && entry.message.take().is_some()
        {
            self.redraw_message(client);
        }
    }

    /// Takes down every message whose time is up.
    pub(crate) fn expire_messages(&mut self) {
        let now = self.clock.now();
        let due: Vec<ClientId> = self
            .clients
            .iter()
            .filter(|(_, entry)| matches!(&entry.message, Some(Message { expiry: Some(at), .. }) if *at <= now))
            .map(|(&id, _)| id)
            .collect();
        for id in due {
            self.clear_message(id);
        }
    }

    /// Has `client`'s session redrawn, so its message appears or goes.
    fn redraw_message(&mut self, client: ClientId) {
        let attached = self.clients.get(&client).and_then(|entry| entry.attached);
        if let Some(session) = attached {
            self.mark_dirty(session);
        }
    }

    /// Ends every held Escape that is due, returning the actions each client's
    /// input comes to, in client order.
    pub(crate) fn expire_keys(&mut self) -> Vec<(ClientId, Vec<InputAction>)> {
        let now = self.clock.now();
        let mut due: Vec<ClientId> = self
            .clients
            .iter()
            .filter(|(_, entry)| entry.keys.deadline().is_some_and(|at| at <= now))
            .map(|(&id, _)| id)
            .collect();
        due.sort_unstable();
        due.into_iter()
            .filter_map(|id| {
                let entry = self.clients.get_mut(&id)?;
                let actions = entry.keys.expire(now, &self.config.keys);
                self.clear_message_on_keys(id, &actions);
                Some((id, actions))
            })
            .collect()
    }

    /// Releases every held update that has lasted [`SYNC_TIMEOUT`], so its
    /// pane shows what has arrived, and has the sessions showing them redrawn.
    pub(crate) fn expire_syncs(&mut self) {
        let now = self.clock.now();
        for session in self.sessions.values_mut() {
            let active = session.active;
            for (&id, window) in &mut session.windows {
                let due: Vec<PaneId> = window
                    .panes
                    .values()
                    .filter(|pane| {
                        pane.sync_since
                            .is_some_and(|since| since + SYNC_TIMEOUT <= now)
                    })
                    .map(|pane| pane.id)
                    .collect();
                for pane_id in due {
                    let shown = id == active && window.shows(pane_id);
                    if let Some(pane) = window.panes.get_mut(&pane_id) {
                        pane.screen.release_sync();
                        pane.sync_since = None;
                        session.dirty |= shown;
                    }
                }
            }
        }
    }

    /// The earliest moment the state has something to do without being
    /// messaged: the first of every pending timer. Add new timers here.
    pub(crate) fn next_deadline(&self) -> Option<Instant> {
        let key_timers = self.clients.values().filter_map(|c| c.keys.deadline());
        let messages = self
            .clients
            .values()
            .filter_map(|c| c.message.as_ref()?.expiry);
        let syncs = self
            .sessions
            .values()
            .flat_map(|session| session.windows.values())
            .flat_map(|window| window.panes.values())
            .filter_map(|pane| Some(pane.sync_since? + SYNC_TIMEOUT));
        key_timers.chain(messages).chain(syncs).min()
    }

    /// The current time by the state's clock.
    pub(crate) fn now(&self) -> Instant {
        self.clock.now()
    }

    /// Whether a frame is owed for changes that began at `started`: true once
    /// [`MAX_FRAME_GAP`] has passed since then by the state's clock.
    pub(crate) fn frame_due(&self, started: Instant) -> bool {
        self.clock.now().saturating_duration_since(started) >= MAX_FRAME_GAP
    }

    /// How long until [`State::next_deadline`], by the state's clock, zero if
    /// it has passed.
    pub(crate) fn until_deadline(&self) -> Option<Duration> {
        let now = self.clock.now();
        self.next_deadline()
            .map(|at| at.saturating_duration_since(now))
    }

    /// What `key` is bound to in `table`.
    pub(crate) fn binding(&self, key: Key, table: Table) -> Option<&Bound> {
        match table {
            Table::Prefix => self.config.keys.get(&key),
            Table::Root => self.config.keys.root(&key),
        }
    }

    /// The name of the process in `pane`'s foreground, if it can be read.
    pub(crate) fn pane_command(&self, pane: PaneId) -> Option<String> {
        let loc = self.locate(pane)?;
        let window = self.sessions.get(&loc.session)?.windows.get(&loc.window)?;
        window.panes.get(&pane)?.handle.probe.command()
    }

    /// The binding that runs for `binding` when a client is looking at
    /// `focus`: `binding` itself, or the branch of each `if-pane-command` that
    /// the active pane's foreground process selects. `None` when the branch
    /// taken is missing. A process whose name cannot be read matches nothing.
    pub(crate) fn resolve_binding<'a>(
        &self,
        binding: &'a Binding,
        focus: Focus,
    ) -> Option<&'a Binding> {
        let Binding::IfPaneCommand {
            pattern,
            then,
            otherwise,
        } = binding
        else {
            return Some(binding);
        };
        let matched = self
            .pane_command(focus.pane)
            .is_some_and(|name| pattern.is_match(&name));
        let branch = if matched {
            Some(then)
        } else {
            otherwise.as_ref()
        };
        self.resolve_binding(branch?, focus)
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
    /// pass until they fit, as frames are.
    pub(crate) fn send_host_modes(&mut self, client: ClientId) {
        let msg = ServerMessage::HostModes {
            mouse: self.config.keys.mouse(),
            focus_events: self.config.keys.focus_events(),
        };
        let Some(entry) = self.clients.get_mut(&client) else {
            tracing::debug!(%client, "host modes for an unknown client dropped");
            return;
        };
        let full = offer(client, &entry.tx, msg) == Delivery::Full;
        if full && !entry.needs_host_modes {
            tracing::warn!(%client, "client outbox full; host modes owed");
        }
        entry.needs_host_modes = full;
    }

    /// The byte `send-prefix` types: the first prefix key.
    pub(crate) fn prefix_byte(&self) -> u8 {
        self.config.keys.prefix()
    }

    /// The byte `send-prefix -2` types, if `prefix2` is set.
    pub(crate) fn prefix2_byte(&self) -> Option<u8> {
        self.config.keys.prefix2()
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

    /// Feeds a pane's output to its screen and writes the terminal's replies
    /// (such as cursor position reports) back to the pane. Only output in a
    /// session's active window changes what its clients see. A held update
    /// is drawn as it stood when it began, and has [`SYNC_TIMEOUT`] from
    /// then; one beginning in the read that ended another starts afresh.
    pub(crate) fn pane_output(&mut self, pane: PaneId, bytes: &[u8]) {
        let Some(loc) = self.locate(pane) else {
            // Output can race the pane's removal; there is nothing to draw.
            tracing::debug!(%pane, "output from an unknown pane dropped");
            return;
        };
        let Some(session) = self.sessions.get_mut(&loc.session) else {
            return;
        };
        let active = session.active == loc.window;
        let Some(window) = session.windows.get_mut(&loc.window) else {
            return;
        };
        let shown = active && window.shows(pane);
        let Some(target) = window.panes.get_mut(&pane) else {
            return;
        };
        let epoch = target.screen.sync_epoch();
        let replies = target.screen.feed(bytes);
        let held = target.screen.sync_open();
        let began = target.screen.sync_epoch() != epoch;
        target.sync_since = match target.sync_since {
            _ if !held => None,
            Some(since) if !began => Some(since),
            _ => Some(self.clock.now()),
        };
        if shown && (began || !held) {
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
            let (offset, history) = pane.screen.scroll_position();
            panes.push(PaneView {
                rect,
                snapshot: pane.screen.snapshot(),
                scroll: (offset > 0).then_some((offset, history)),
                border: pane.highlight.map(|highlight| Pulse {
                    options: self.config.look.pulse,
                    age: highlight.age(self.tick),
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

    /// Whether the state needs ticks: a highlight pulses in some session's
    /// visible window, or a pane resize is waiting for room in its pane's
    /// queue, which each render retries.
    pub(crate) fn is_animating(&self) -> bool {
        self.pulsing_sessions().next().is_some()
            || self.sessions.values().any(|session| session.resize_pending)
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

    /// One round of frames for every client that needs one, after any host
    /// modes a client is owed.
    fn render_pass(&mut self) {
        let owed: Vec<ClientId> = self
            .clients
            .iter()
            .filter(|(_, client)| client.needs_host_modes)
            .map(|(&id, _)| id)
            .collect();
        for id in owed {
            self.send_host_modes(id);
        }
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
        let look = self.config.look;
        for (id, session) in wanted {
            let view = views.entry(session).or_insert_with(|| self.view(session));
            let (Some(view), Some(client)) = (view.as_ref(), self.clients.get_mut(&id)) else {
                continue;
            };
            if send_frame(id, client, view, &look) == Delivery::Closed {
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
fn send_frame(id: ClientId, client: &mut ClientEntry, view: &View, look: &Look) -> Delivery {
    let mut grid = compose(client.size, view, look);
    if let Some(message) = &client.message {
        overlay_message(&mut grid.cells, grid.size, &message.cells);
    }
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
mod tests;
