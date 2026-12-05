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
mod tests {
    use flummux_config::Options;
    use flummux_protocol::{Attrs, Color, Size};

    use super::super::harness::{Command, Harness, P0, P1, WindowId, human};
    use super::*;
    use crate::clock::Clock;
    use crate::command::{Axis, WindowTarget};
    use crate::render::{BorderStyle, PulseOptions};
    use crate::settings::ServerConfig;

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

    #[test]
    fn display_message_replaces_the_one_showing_and_needs_a_known_client() {
        let (mut h, _rx) = Harness::viewing(16);
        let show = |client: u64, text: &str| Command::DisplayMessage {
            client: ClientId(client),
            text: text.to_owned(),
        };
        h.run(human(1), show(1, "first")).unwrap();
        h.run(human(1), show(1, "second")).unwrap();
        let shown = h.state.clients[&ClientId(1)].message.clone();
        assert_eq!(shown.map(|m| m.text).as_deref(), Some("second"));
        let err = h.run(human(1), show(7, "x")).unwrap_err();
        assert_eq!(err.to_string(), "can't find client: client 7");
    }

    /// Shows `text` on client 1's bottom row.
    fn show_message(h: &mut Harness, text: &str) {
        let cmd = Command::DisplayMessage {
            client: ClientId(1),
            text: text.into(),
        };
        h.run(human(1), cmd).unwrap();
    }

    /// `h` with client 1 attached to a session, showing the message "hi".
    fn showing_message(mut h: Harness) -> (Harness, mpsc::Receiver<ServerMessage>) {
        let rx = h.client(1, 80, 24);
        h.create(Some("a"));
        h.attach(1, Some("a")).unwrap();
        show_message(&mut h, "hi");
        (h, rx)
    }

    /// A harness with `edit` applied to its options and the message "hi" on
    /// client 1, which stays until a key because `display-time` is 0.
    fn harness_with_lasting_message(
        edit: impl FnOnce(&mut Options),
    ) -> (Harness, mpsc::Receiver<ServerMessage>) {
        showing_message(Harness::with_options(|o| {
            o.display_time = 0;
            edit(o);
        }))
    }

    fn has_message(h: &Harness) -> bool {
        h.state.clients[&ClientId(1)].message.is_some()
    }

    #[test]
    fn host_reports_do_not_clear_the_message_but_keys_do() {
        let (mut h, _rx) = harness_with_lasting_message(|o| {
            o.focus_events = true;
            o.mouse = true;
        });
        h.state.feed_keys(ClientId(1), b"\x1b[O\x1b[I");
        h.state.feed_keys(ClientId(1), b"\x1b[<0;5;5M\x1b[<0;5;5m");
        assert!(has_message(&h));
        h.state.feed_keys(ClientId(1), b"x");
        assert!(!has_message(&h));
    }

    /// A harness under `config_text` showing a lasting message, which has typed
    /// `first` and then `read`: nothing comes of `read`, and when the deadline
    /// passes it is forwarded as typed and the message goes.
    fn assert_deadline_clears_the_message(config_text: &str, first: &[u8], read: &[u8]) {
        let config = flummux_config::parse(config_text).unwrap();
        let resolved = ServerConfig::resolve(&config, Some("/bin/sh")).unwrap();
        let (mut h, _rx) = showing_message(Harness::configured(resolved, 16));
        h.state.feed_keys(ClientId(1), first);
        show_message(&mut h, "hi");
        assert_eq!(h.state.feed_keys(ClientId(1), read), []);
        assert!(has_message(&h));
        h.clock.advance(Duration::from_millis(10));
        let [(_, actions)] = &h.state.expire_keys()[..] else {
            panic!("the held key was due");
        };
        assert_eq!(actions, &[InputAction::Forward(read.to_vec())]);
        assert!(!has_message(&h));
    }

    /// Options for a lasting message, with `M-h` bound at the root so that an
    /// Escape typed without the prefix is held for `escape-time`.
    const ROOT_BOUND: &str =
        "[options]\ndisplay-time = 0\n[root-bindings]\n\"M-h\" = \"select-pane -L\"";

    #[test]
    fn the_prefix_alone_clears_the_message() {
        let (mut h, _rx) = harness_with_lasting_message(|_| {});
        assert_eq!(h.state.feed_keys(ClientId(1), b"\x02"), []);
        assert!(!has_message(&h));
    }

    #[test]
    fn a_held_escape_resolved_by_the_deadline_clears_the_message() {
        assert_deadline_clears_the_message(ROOT_BOUND, b"", b"\x1b");
    }

    #[test]
    fn a_part_way_root_key_forwarded_by_the_deadline_clears_the_message() {
        assert_deadline_clears_the_message(ROOT_BOUND, b"", b"\x1b[1;");
    }

    #[test]
    fn a_repeat_window_partial_resolved_by_the_deadline_clears_the_message() {
        let options = "[options]\ndisplay-time = 0\n";
        assert_deadline_clears_the_message(options, b"\x02\x1b[1;5A", b"\x1b[");
    }

    #[test]
    fn message_is_laid_out_again_when_the_client_resizes() {
        let (mut h, _rx) = Harness::viewing(16);
        show_message(&mut h, "a long message");
        let cells = |h: &Harness| {
            h.state.clients[&ClientId(1)]
                .message
                .as_ref()
                .unwrap()
                .cells
                .len()
        };
        assert_eq!(cells(&h), 80);
        h.state
            .resize_client(ClientId(1), Size::new(5, 24))
            .unwrap();
        assert_eq!(cells(&h), 5);
    }

    #[test]
    fn display_time_zero_keeps_the_message_until_a_key() {
        let (mut h, _rx) = harness_with_lasting_message(|_| {});
        assert_eq!(h.state.next_deadline(), None);
        h.clock.advance(Duration::from_secs(3600));
        h.state.expire_messages();
        assert!(has_message(&h));
        h.state.feed_keys(ClientId(1), b"x");
        assert!(!has_message(&h));
    }

    const BSU: &[u8] = b"\x1b[?2026h";
    const ESU: &[u8] = b"\x1b[?2026l";

    fn first_cell(h: &Harness) -> char {
        h.state.view(SessionId(0)).unwrap().panes[0].snapshot.cells[0].ch
    }

    /// Feeds `parts` to the first pane as one read, and says whether the
    /// session was redrawn and what its first cell shows.
    fn drawn_after(h: &mut Harness, parts: &[&[u8]]) -> (bool, char) {
        h.state.pane_output(P0, &parts.concat());
        (h.take_dirty(0), first_cell(h))
    }

    /// Moves the clock on by `ms`, ends the held updates that are due and says
    /// whether the session was redrawn.
    fn redrawn_after(h: &mut Harness, ms: u64) -> bool {
        h.clock.advance(Duration::from_millis(ms));
        h.state.expire_syncs();
        h.take_dirty(0)
    }

    fn sync_harness() -> Harness {
        let mut h = Harness::safe();
        h.create(Some("a"));
        h.take_dirty(0);
        h
    }

    #[test]
    fn output_inside_an_update_is_not_drawn_until_it_ends() {
        let mut h = sync_harness();
        assert_eq!(
            drawn_after(&mut h, &[BSU, b"x"]),
            (true, ' '),
            "the screen as the update began is drawn"
        );
        assert_eq!(drawn_after(&mut h, &[ESU]), (true, 'x'));
    }

    #[test]
    fn an_update_that_never_ends_is_shown_after_the_deadline() {
        let mut h = sync_harness();
        h.state.pane_output(P0, &[BSU, b"x"].concat());
        h.take_dirty(0);
        assert!(!redrawn_after(&mut h, 149));
        assert_eq!(first_cell(&h), ' ');
        assert!(redrawn_after(&mut h, 1));
        assert_eq!(first_cell(&h), 'x');
        h.state.pane_output(P0, b"y");
        assert!(h.take_dirty(0));
        assert_eq!(first_cell(&h), 'x');
    }

    #[test]
    fn the_sync_deadline_is_the_next_deadline() {
        let mut h = sync_harness();
        assert_eq!(h.state.next_deadline(), None);
        let start = h.clock.now();
        h.state.pane_output(P0, &[BSU, b"x"].concat());
        assert_eq!(h.state.next_deadline(), Some(start + SYNC_TIMEOUT));
        h.state.pane_output(P0, ESU);
        assert_eq!(h.state.next_deadline(), None);
    }

    #[test]
    fn a_resize_ends_the_deadline_of_the_update_it_ended() {
        let (mut h, _rx) = Harness::viewing(16);
        h.state.pane_output(P0, BSU);
        assert!(h.state.next_deadline().is_some());
        h.clock.advance(Duration::from_millis(100));
        h.resize(1, Size::new(60, 20)).unwrap();
        assert_eq!(h.state.next_deadline(), None);
        h.state.pane_output(P0, &[BSU, b"x"].concat());
        redrawn_after(&mut h, 60);
        assert_eq!(first_cell(&h), ' ', "the new freeze is still held");
        assert_eq!(
            h.state.next_deadline(),
            Some(h.clock.now() + Duration::from_millis(90))
        );
    }

    #[test]
    fn a_second_begin_keeps_the_first_timestamp() {
        let mut h = sync_harness();
        let start = h.clock.now();
        h.state.pane_output(P0, BSU);
        h.clock.advance(Duration::from_millis(100));
        h.state.pane_output(P0, BSU);
        assert_eq!(h.state.next_deadline(), Some(start + SYNC_TIMEOUT));
    }

    #[test]
    fn an_update_closing_on_a_hidden_pane_draws_nothing() {
        let mut h = sync_harness();
        h.new_window(0, false);
        h.take_dirty(0);
        h.state.pane_output(P1, &[BSU, b"x", ESU].concat());
        assert!(!h.take_dirty(0));
        assert_eq!(h.state.next_deadline(), None);
    }

    /// A session whose window is split in two, zoomed on the first pane, so
    /// the second is hidden.
    fn zoomed_sync_harness() -> Harness {
        let mut h = sync_harness();
        assert_eq!(h.split(0, Axis::LeftRight, false), P1);
        h.run(
            human(0),
            Command::ZoomPane {
                window: WindowId(0),
            },
        )
        .unwrap();
        h.take_dirty(0);
        h
    }

    #[test]
    fn an_update_expiring_on_a_pane_hidden_by_zoom_draws_nothing() {
        let mut h = zoomed_sync_harness();
        h.state.pane_output(P1, BSU);
        assert!(!h.take_dirty(0));
        let held = u64::try_from(SYNC_TIMEOUT.as_millis()).unwrap();
        assert!(!redrawn_after(&mut h, held));
        assert_eq!(h.state.next_deadline(), None);
    }

    #[test]
    fn output_on_a_pane_hidden_by_zoom_draws_nothing() {
        let mut h = zoomed_sync_harness();
        h.state.pane_output(P1, b"x");
        assert!(!h.take_dirty(0));
        h.state.pane_output(P0, b"x");
        assert!(h.take_dirty(0));
    }

    #[test]
    fn output_after_a_released_update_renders_at_once() {
        let mut h = sync_harness();
        h.state.pane_output(P0, BSU);
        h.clock.advance(SYNC_TIMEOUT);
        h.state.expire_syncs();
        h.take_dirty(0);
        assert_eq!(h.state.next_deadline(), None);
        for _ in 0..2 {
            h.state.pane_output(P0, b"z");
            assert!(h.take_dirty(0));
        }
        assert_eq!(h.state.next_deadline(), None);
    }

    #[test]
    fn output_before_a_begin_in_the_same_read_is_drawn() {
        let mut h = sync_harness();
        assert_eq!(drawn_after(&mut h, &[b"x", BSU, b"\ry"]), (true, 'x'));
    }

    #[test]
    fn an_update_ending_and_another_beginning_in_one_read_draws_the_first() {
        let mut h = sync_harness();
        h.state.pane_output(P0, &[BSU, b"a"].concat());
        h.clock.advance(Duration::from_millis(100));
        assert_eq!(
            drawn_after(&mut h, &[ESU, BSU, b"\rb"]),
            (true, 'a'),
            "the finished update is drawn"
        );
        assert!(
            !redrawn_after(&mut h, 60),
            "the new update has its own 150 ms"
        );
        assert_eq!(first_cell(&h), 'a');
    }
}
