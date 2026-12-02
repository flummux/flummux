//! The server's state and the one place it changes: [`State::dispatch`].

use std::collections::{BTreeMap, HashMap};

use flummux_protocol::{ServerMessage, Size};
use tokio::sync::mpsc;

use crate::command::{Actor, Command, CommandError, Outcome};
use crate::keys::PrefixDecoder;
use crate::model::{ClientEntry, ClientId, Pane, PaneId, Session, SessionId, WindowId};
use crate::policy::{self, PaneOwner, Policy};
use crate::pty::PaneSpawner;

mod events;
#[cfg(test)]
mod harness;
mod panes;
mod sessions;
mod sizing;
mod spawn;

/// Where a pane lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PaneLoc {
    /// The session that owns it.
    session: SessionId,
    /// The window it is in.
    window: WindowId,
}

/// Everything the server knows: sessions, clients and how to start panes.
pub(crate) struct State {
    sessions: BTreeMap<SessionId, Session>,
    clients: HashMap<ClientId, ClientEntry>,
    policy: Policy,
    spawner: Box<dyn PaneSpawner>,
    default_command: Vec<String>,
    pane_env: Vec<(String, String)>,
    next_pane: u32,
    next_window: u32,
    next_session: u32,
    /// Sessions in the order they were last created or attached, most recent
    /// last, so an attach that names no session picks the most recent one
    /// still alive.
    usage: Vec<SessionId>,
    /// Clients to drop at the end of the current event: their connection
    /// closed, or a message ending their attachment could not be queued.
    gone: Vec<ClientId>,
}

impl State {
    /// An empty state. `default_command` runs in sessions that name no
    /// command; `pane_env` is added to every pane's environment.
    pub(crate) fn new(
        policy: Policy,
        spawner: Box<dyn PaneSpawner>,
        default_command: Vec<String>,
        pane_env: Vec<(String, String)>,
    ) -> State {
        State {
            sessions: BTreeMap::new(),
            clients: HashMap::new(),
            policy,
            spawner,
            default_command,
            pane_env,
            next_pane: 0,
            next_window: 0,
            next_session: 0,
            usage: Vec::new(),
            gone: Vec::new(),
        }
    }

    /// Runs `cmd` on behalf of `actor`. The only caller of `policy::check`, so
    /// that no front end can change state without being checked.
    ///
    /// # Errors
    ///
    /// [`CommandError`] if policy refuses the actor or the command cannot be
    /// carried out. Unknown ids are errors, never panics.
    pub(crate) fn dispatch(
        &mut self,
        actor: &Actor,
        cmd: Command,
    ) -> Result<Outcome, CommandError> {
        let pane_owner = match &cmd {
            Command::SendInput { pane, .. } => Some(self.owner_of(*pane)),
            _ => None,
        };
        policy::check(&self.policy, actor, cmd.kind(), pane_owner).map_err(CommandError::Denied)?;
        match cmd {
            Command::NewSession {
                name,
                command,
                cwd,
                size,
            } => self.new_session(actor, name, command, cwd, size),
            Command::AttachClient { client, target } => self.attach_client(client, target),
            Command::DetachClient { client } => self.detach_client(client),
            Command::ResizeClient { client, size } => self.resize_client(client, size),
            Command::SendInput { pane, bytes } => self.send_input(pane, bytes),
        }
    }

    /// Registers a connected client. The event loop passes a placeholder
    /// size and sends `ResizeClient` with the real one before attaching it.
    pub(crate) fn add_client(&mut self, id: ClientId, tx: mpsc::Sender<ServerMessage>, size: Size) {
        self.clients.insert(
            id,
            ClientEntry {
                tx,
                size: Size::new(size.cols, size.rows),
                attached: None,
                needs_full: true,
                last_frame: None,
                keys: PrefixDecoder::default(),
            },
        );
    }

    /// Forgets a client, detaching it first so its session's size is
    /// recomputed without it.
    pub(crate) fn remove_client(&mut self, id: ClientId) {
        let actor = Actor::Human { client: id };
        if let Err(err) = self.dispatch(&actor, Command::DetachClient { client: id }) {
            tracing::debug!(%err, "removing a client that is not registered");
        }
        self.clients.remove(&id);
    }

    /// Drops a session, for example because its process exited. Clients that
    /// were attached to it are left unattached; telling them is the caller's
    /// job because only it knows why the session went.
    pub(crate) fn remove_session(&mut self, id: SessionId) {
        self.sessions.remove(&id);
        for client in self.clients.values_mut() {
            if client.attached == Some(id) {
                client.attached = None;
            }
        }
        self.usage.retain(|used| *used != id);
    }

    /// Marks `id` as the most recently used session.
    fn touch(&mut self, id: SessionId) {
        self.usage.retain(|used| *used != id);
        self.usage.push(id);
    }

    /// True when there are no sessions and no clients.
    pub(crate) fn is_empty(&self) -> bool {
        self.sessions.is_empty() && self.clients.is_empty()
    }

    /// Where `pane` lives, if it exists.
    fn locate(&self, pane: PaneId) -> Option<PaneLoc> {
        self.sessions.values().find_map(|session| {
            session
                .windows
                .values()
                .find(|window| window.panes.contains_key(&pane))
                .map(|window| PaneLoc {
                    session: session.id,
                    window: window.id,
                })
        })
    }

    /// The session that owns `pane`.
    pub(crate) fn session_for_pane(&self, pane: PaneId) -> Option<SessionId> {
        self.locate(pane).map(|loc| loc.session)
    }

    /// Who owns `pane`; unowned when it does not exist, so an agent probing
    /// unknown ids is refused by policy rather than told what exists.
    fn owner_of(&self, pane: PaneId) -> PaneOwner {
        let owner = self.locate(pane).and_then(|loc| {
            let window = self.sessions.get(&loc.session)?.windows.get(&loc.window)?;
            window.panes.get(&pane)?.owner
        });
        PaneOwner(owner)
    }

    /// The live pane `pane`, for changing.
    fn pane_mut(&mut self, pane: PaneId) -> Option<&mut Pane> {
        let loc = self.locate(pane)?;
        self.sessions
            .get_mut(&loc.session)?
            .windows
            .get_mut(&loc.window)?
            .panes
            .get_mut(&pane)
    }
}
