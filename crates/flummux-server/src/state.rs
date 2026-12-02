//! The server's state and the one place it changes: [`State::dispatch`].

use std::collections::{BTreeMap, HashMap};

use flummux_protocol::{DetachReason, ServerMessage, Size};
use tokio::sync::mpsc::{self, error::TrySendError};

use crate::command::{Actor, Command, CommandError, Outcome};
use crate::keys::PrefixDecoder;
use crate::model::{ClientEntry, ClientId, Pane, PaneId, Session, SessionId};
use crate::policy::{self, PaneOwner, Policy};
use crate::pty::{PaneRequest, PaneSpawner, SpawnSpec};
use crate::screen::new_screen;

mod events;

/// The longest session name, in bytes.
const MAX_NAME_BYTES: usize = 64;

/// Everything the server knows: sessions, clients and how to start panes.
pub(crate) struct State {
    sessions: BTreeMap<SessionId, Session>,
    clients: HashMap<ClientId, ClientEntry>,
    policy: Policy,
    spawner: Box<dyn PaneSpawner>,
    default_command: Vec<String>,
    pane_env: Vec<(String, String)>,
    next_pane: u32,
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

    /// The session that owns `pane`.
    pub(crate) fn session_for_pane(&self, pane: PaneId) -> Option<SessionId> {
        self.sessions
            .values()
            .find(|s| s.pane.id == pane)
            .map(|s| s.id)
    }

    /// Who owns `pane`; unowned when it does not exist, so an agent probing
    /// unknown ids is refused by policy rather than told what exists.
    fn owner_of(&self, pane: PaneId) -> PaneOwner {
        let owner = self
            .sessions
            .values()
            .find(|s| s.pane.id == pane)
            .and_then(|s| s.pane.owner);
        PaneOwner(owner)
    }

    fn new_session(
        &mut self,
        actor: &Actor,
        name: Option<String>,
        command: Option<Vec<String>>,
        cwd: Option<std::path::PathBuf>,
        size: Size,
    ) -> Result<Outcome, CommandError> {
        let name = match name {
            Some(name) => self.validate_name(name)?,
            None => self.default_name(),
        };
        let size = Size::new(size.cols, size.rows);
        let pane_id = PaneId(self.next_pane);
        let mut env = self.pane_env.clone();
        env.push(("FLUMMUX_PANE".to_owned(), pane_id.to_string()));
        let spec = SpawnSpec {
            argv: command.unwrap_or_else(|| self.default_command.clone()),
            cwd,
            env,
        };
        let handle = self.spawner.spawn(pane_id, spec, size)?;
        let id = SessionId(self.next_session);
        self.next_pane += 1;
        self.next_session += 1;
        let owner = match actor {
            Actor::Agent { id, .. } => Some(*id),
            Actor::Human { .. } => None,
        };
        let pane = Pane {
            id: pane_id,
            owner,
            handle,
            screen: new_screen(size),
        };
        let session = Session {
            id,
            name: name.clone(),
            pane,
            size,
            dirty: false,
        };
        self.sessions.insert(id, session);
        self.touch(id);
        Ok(Outcome::SessionCreated { session: id, name })
    }

    fn validate_name(&self, name: String) -> Result<String, CommandError> {
        if name.is_empty()
            || name.len() > MAX_NAME_BYTES
            || name.contains(':')
            || name.contains('.')
            // The exit line prints the name to the user's terminal, where a
            // control character would be interpreted as an escape sequence.
            || name.chars().any(char::is_control)
        {
            return Err(CommandError::InvalidSessionName(name));
        }
        if self.sessions.values().any(|s| s.name == name) {
            return Err(CommandError::DuplicateSession(name));
        }
        Ok(name)
    }

    /// The smallest non-negative integer no session is named after (one of
    /// `0..=len` is always free), so names freed by exited sessions are reused
    /// like tmux does.
    fn default_name(&self) -> String {
        (0..=self.sessions.len())
            .map(|n| n.to_string())
            .find(|n| self.sessions.values().all(|s| &s.name != n))
            .unwrap_or_default()
    }

    fn attach_client(
        &mut self,
        client: ClientId,
        target: Option<String>,
    ) -> Result<Outcome, CommandError> {
        if !self.clients.contains_key(&client) {
            return Err(CommandError::ClientNotFound(client));
        }
        let session = self.find_session(target)?;
        let old = self.clients.get_mut(&client).and_then(|c| {
            c.needs_full = true;
            c.attached.replace(session)
        });
        if let Some(old) = old.filter(|old| *old != session) {
            self.recompute_size(old);
        }
        self.recompute_size(session);
        self.touch(session);
        let name = self
            .sessions
            .get(&session)
            .map(|s| s.name.clone())
            .unwrap_or_default();
        Ok(Outcome::Attached { session, name })
    }

    fn find_session(&self, target: Option<String>) -> Result<SessionId, CommandError> {
        if self.sessions.is_empty() {
            return Err(CommandError::NoSessions);
        }
        match target {
            None => self.usage.last().copied().ok_or(CommandError::NoSessions),
            Some(name) => self
                .sessions
                .values()
                .find(|s| s.name == name)
                .map(|s| s.id)
                .ok_or(CommandError::SessionNotFound(name)),
        }
    }

    fn detach_client(&mut self, client: ClientId) -> Result<Outcome, CommandError> {
        let entry = self
            .clients
            .get_mut(&client)
            .ok_or(CommandError::ClientNotFound(client))?;
        if let Some(old) = entry.attached.take() {
            self.send_detached(client, DetachReason::Requested);
            self.recompute_size(old);
        }
        Ok(Outcome::Detached)
    }

    fn resize_client(&mut self, client: ClientId, size: Size) -> Result<Outcome, CommandError> {
        let entry = self
            .clients
            .get_mut(&client)
            .ok_or(CommandError::ClientNotFound(client))?;
        entry.size = Size::new(size.cols, size.rows);
        entry.needs_full = true;
        if let Some(session) = entry.attached {
            self.recompute_size(session);
        }
        Ok(Outcome::Resized)
    }

    fn send_input(&mut self, pane: PaneId, bytes: Vec<u8>) -> Result<Outcome, CommandError> {
        let session = self
            .sessions
            .values()
            .find(|s| s.pane.id == pane)
            .ok_or(CommandError::PaneNotFound(pane))?;
        match session.pane.handle.tx.try_send(PaneRequest::Write(bytes)) {
            Ok(()) => Ok(Outcome::InputSent),
            Err(TrySendError::Full(_)) => Err(CommandError::PaneBusy(pane)),
            Err(TrySendError::Closed(_)) => Err(CommandError::PaneNotFound(pane)),
        }
    }

    /// Fits a session to the smallest client attached to it, like tmux, so
    /// every attached terminal can show the whole pane. Unchanged when nobody
    /// is attached, so the pane keeps its last good size.
    fn recompute_size(&mut self, id: SessionId) {
        let size = self
            .clients
            .values()
            .filter(|c| c.attached == Some(id))
            .map(|c| c.size)
            .reduce(Size::min);
        let (Some(size), Some(session)) = (size, self.sessions.get_mut(&id)) else {
            return;
        };
        if session.size == size {
            return;
        }
        // `try_send` only: the state loop must never wait on a pane. Commit
        // the new size only once the pane has it, so the screen and the PTY
        // never disagree; a full queue leaves the old size in place and the
        // next recompute retries because the sizes still differ.
        match session.pane.handle.tx.try_send(PaneRequest::Resize(size)) {
            Ok(()) => {
                session.size = size;
                session.pane.screen.resize(size);
                session.dirty = true;
                // Every viewer's picture changes, not just the resizing
                // client's, and a diff against the old layout could leave
                // stale cells behind.
                for client in self.clients.values_mut() {
                    if client.attached == Some(id) {
                        client.needs_full = true;
                    }
                }
            }
            Err(TrySendError::Full(_)) => {
                tracing::warn!(pane = %session.pane.id, "pane queue full; resize deferred");
            }
            Err(TrySendError::Closed(_)) => {
                tracing::debug!(pane = %session.pane.id, "pane is gone; not resizing");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AgentId;
    use crate::testing::{Receivers, Spawned, fake_state};

    struct Harness {
        state: State,
        spawned: Spawned,
        receivers: Receivers,
    }

    impl Harness {
        fn new(policy: Policy, capacity: usize) -> Harness {
            let (state, spawned, receivers) = fake_state(policy, capacity);
            Harness {
                state,
                spawned,
                receivers,
            }
        }

        fn safe() -> Harness {
            Harness::new(Policy::safe(), 16)
        }

        fn run(&mut self, actor: Actor, cmd: Command) -> Result<Outcome, CommandError> {
            self.state.dispatch(&actor, cmd)
        }

        fn create(&mut self, name: Option<&str>) -> Outcome {
            let cmd = Command::NewSession {
                name: name.map(str::to_owned),
                command: None,
                cwd: None,
                size: Size::new(80, 24),
            };
            self.run(human(0), cmd).unwrap()
        }

        fn client(&mut self, n: u64, cols: u16, rows: u16) -> mpsc::Receiver<ServerMessage> {
            let (tx, rx) = mpsc::channel(8);
            self.state
                .add_client(ClientId(n), tx, Size::new(cols, rows));
            rx
        }

        fn attach(&mut self, n: u64, target: Option<&str>) -> Result<Outcome, CommandError> {
            let cmd = Command::AttachClient {
                client: ClientId(n),
                target: target.map(str::to_owned),
            };
            self.run(human(n), cmd)
        }

        fn detach(&mut self, n: u64) {
            let cmd = Command::DetachClient {
                client: ClientId(n),
            };
            self.run(human(n), cmd).unwrap();
        }

        /// Everything queued for `pane` so far.
        fn requests(&self, pane: u32) -> Vec<PaneRequest> {
            let mut receivers = self.receivers.lock().unwrap();
            let rx = receivers.get_mut(&PaneId(pane)).unwrap();
            std::iter::from_fn(|| rx.try_recv().ok()).collect()
        }
    }

    fn human(n: u64) -> Actor {
        Actor::Human {
            client: ClientId(n),
        }
    }

    fn agent(n: u64) -> Actor {
        Actor::Agent {
            id: AgentId(n),
            origin_pane: None,
        }
    }

    fn type_into(pane: u32) -> Command {
        Command::SendInput {
            pane: PaneId(pane),
            bytes: b"x".to_vec(),
        }
    }

    fn session_name(outcome: &Outcome) -> &str {
        match outcome {
            Outcome::SessionCreated { name, .. } | Outcome::Attached { name, .. } => name,
            other => panic!("unexpected outcome {other:?}"),
        }
    }

    #[test]
    fn new_session_spawns_default_command_with_pane_env() {
        let mut h = Harness::safe();
        h.create(None);
        let spawned = h.spawned.lock().unwrap();
        let (pane, spec, size) = &spawned[0];
        assert_eq!(*pane, PaneId(0));
        assert_eq!(spec.argv, ["/bin/sh"]);
        assert!(spec.env.contains(&("FLUMMUX_PANE".into(), "%0".into())));
        assert!(spec.env.contains(&("TERM".into(), "xterm".into())));
        assert_eq!(*size, Size::new(80, 24));
    }

    #[test]
    fn session_names_default_to_lowest_free_integer() {
        let mut h = Harness::safe();
        let first = h.create(None);
        let second = h.create(None);
        assert_eq!(session_name(&first), "0");
        assert_eq!(session_name(&second), "1");
        let Outcome::SessionCreated { session, .. } = first else {
            panic!("expected a created session");
        };
        h.state.remove_session(session);
        assert_eq!(session_name(&h.create(None)), "0");
    }

    #[test]
    fn duplicate_and_invalid_names_are_rejected() {
        let mut h = Harness::safe();
        h.create(Some("a"));
        let again = h.run(
            human(0),
            Command::NewSession {
                name: Some("a".into()),
                command: None,
                cwd: None,
                size: Size::new(80, 24),
            },
        );
        assert!(matches!(again, Err(CommandError::DuplicateSession(n)) if n == "a"));
        for bad in [
            "a:b",
            "a.b",
            "",
            "a\x1b[2J",
            "a\nb",
            "\u{9b}",
            &"x".repeat(65),
        ] {
            let cmd = Command::NewSession {
                name: Some(bad.into()),
                command: None,
                cwd: None,
                size: Size::new(80, 24),
            };
            let result = h.run(human(0), cmd);
            assert!(matches!(result, Err(CommandError::InvalidSessionName(_))));
        }
        assert_eq!(h.spawned.lock().unwrap().len(), 1);
    }

    #[test]
    fn attach_without_target_uses_last_used() {
        let mut h = Harness::safe();
        let _rx = h.client(1, 80, 24);
        h.create(Some("a"));
        h.create(Some("b"));
        let outcome = h.attach(1, None).unwrap();
        assert_eq!(session_name(&outcome), "b");
        h.attach(1, Some("a")).unwrap();
        h.detach(1);
        assert_eq!(session_name(&h.attach(1, None).unwrap()), "a");
    }

    #[test]
    fn attach_without_target_falls_back_to_the_most_recently_used_survivor() {
        let mut h = Harness::safe();
        let _rx = h.client(1, 80, 24);
        let Outcome::SessionCreated { session: a, .. } = h.create(Some("a")) else {
            panic!("expected a created session");
        };
        h.create(Some("b"));
        h.create(Some("c"));
        h.attach(1, Some("b")).unwrap();
        h.attach(1, Some("a")).unwrap();
        h.detach(1);
        h.state.remove_session(a);
        // `c` has the highest id, but `b` was used more recently.
        assert_eq!(session_name(&h.attach(1, None).unwrap()), "b");
    }

    #[test]
    fn attach_to_missing_session_errors() {
        let mut h = Harness::safe();
        let _rx = h.client(1, 80, 24);
        assert!(matches!(h.attach(1, None), Err(CommandError::NoSessions)));
        assert!(matches!(
            h.attach(1, Some("x")),
            Err(CommandError::NoSessions)
        ));
        h.create(Some("a"));
        assert!(matches!(
            h.attach(1, Some("x")),
            Err(CommandError::SessionNotFound(n)) if n == "x"
        ));
        assert!(matches!(
            h.attach(9, Some("a")),
            Err(CommandError::ClientNotFound(ClientId(9)))
        ));
    }

    #[test]
    fn session_size_is_min_of_attached_clients() {
        let mut h = Harness::safe();
        let _a = h.client(1, 80, 24);
        let _b = h.client(2, 100, 10);
        h.create(Some("a"));
        h.attach(1, Some("a")).unwrap();
        h.attach(2, Some("a")).unwrap();
        assert_eq!(h.requests(0), [PaneRequest::Resize(Size::new(80, 10))]);
        h.detach(2);
        assert_eq!(h.requests(0), [PaneRequest::Resize(Size::new(80, 24))]);
        assert!(h.state.clients[&ClientId(1)].needs_full);
        let size = Size::new(30, 5);
        let resize = Command::ResizeClient {
            client: ClientId(1),
            size,
        };
        assert!(matches!(h.run(human(1), resize), Ok(Outcome::Resized)));
        assert_eq!(h.requests(0), [PaneRequest::Resize(size)]);
    }

    #[test]
    fn detach_sends_detached_requested() {
        let mut h = Harness::safe();
        let mut rx = h.client(1, 80, 24);
        h.create(Some("a"));
        h.attach(1, Some("a")).unwrap();
        h.detach(1);
        assert_eq!(
            rx.try_recv().unwrap(),
            ServerMessage::Detached {
                reason: DetachReason::Requested
            }
        );
    }

    #[test]
    fn removing_attached_client_detaches_it() {
        let mut h = Harness::safe();
        let _a = h.client(1, 80, 24);
        let _b = h.client(2, 40, 10);
        h.create(Some("a"));
        h.attach(1, Some("a")).unwrap();
        h.attach(2, Some("a")).unwrap();
        h.requests(0);
        h.state.remove_client(ClientId(2));
        assert_eq!(h.requests(0), [PaneRequest::Resize(Size::new(80, 24))]);
        assert!(h.state.session_for_pane(PaneId(0)).is_some());
        assert!(!h.state.is_empty());
        h.state.remove_client(ClientId(1));
        h.state.remove_client(ClientId(1));
        assert!(!h.state.is_empty());
        h.state.remove_session(SessionId(0));
        assert!(h.state.is_empty());
    }

    #[test]
    fn send_input_writes_to_pane() {
        let mut h = Harness::safe();
        h.create(None);
        assert!(matches!(
            h.run(human(0), type_into(0)),
            Ok(Outcome::InputSent)
        ));
        assert_eq!(h.requests(0), [PaneRequest::Write(b"x".to_vec())]);
        assert!(matches!(
            h.run(human(0), type_into(5)),
            Err(CommandError::PaneNotFound(PaneId(5)))
        ));
    }

    #[test]
    fn full_pane_queue_is_pane_busy_not_a_panic() {
        let mut h = Harness::new(Policy::safe(), 1);
        h.create(None);
        h.run(human(0), type_into(0)).unwrap();
        assert!(matches!(
            h.run(human(0), type_into(0)),
            Err(CommandError::PaneBusy(PaneId(0)))
        ));
        h.receivers.lock().unwrap().clear();
        assert!(matches!(
            h.run(human(0), type_into(0)),
            Err(CommandError::PaneNotFound(PaneId(0)))
        ));
    }

    #[test]
    fn agent_created_pane_is_owned_by_agent() {
        let mut h = Harness::safe();
        let cmd = Command::NewSession {
            name: None,
            command: None,
            cwd: None,
            size: Size::new(80, 24),
        };
        h.run(agent(7), cmd).unwrap();
        assert!(h.run(agent(7), type_into(0)).is_ok());
        assert!(matches!(
            h.run(agent(8), type_into(0)),
            Err(CommandError::Denied(_))
        ));
    }

    #[test]
    fn dispatch_denies_agent_detach_in_safe_mode() {
        let mut h = Harness::safe();
        let _rx = h.client(1, 80, 24);
        let detach = Command::DetachClient {
            client: ClientId(1),
        };
        assert!(matches!(
            h.run(agent(7), detach),
            Err(CommandError::Denied(_))
        ));
    }

    #[test]
    fn resize_is_retried_after_a_full_queue_and_screen_stays_in_step() {
        let mut h = Harness::new(Policy::safe(), 1);
        let _rx = h.client(1, 80, 24);
        h.create(Some("a"));
        h.attach(1, Some("a")).unwrap();
        h.run(human(1), type_into(0)).unwrap();
        let small = Size::new(30, 5);
        let resize = || Command::ResizeClient {
            client: ClientId(1),
            size: small,
        };
        h.run(human(1), resize()).unwrap();
        // Nothing was delivered, so neither the session nor its screen moved.
        let session = &h.state.sessions[&SessionId(0)];
        assert_eq!(session.size, Size::new(80, 24));
        assert_eq!(session.pane.screen.size(), Size::new(80, 24));
        assert_eq!(h.requests(0), [PaneRequest::Write(b"x".to_vec())]);
        // With room in the queue, the same size is sent and committed.
        h.run(human(1), resize()).unwrap();
        let session = &h.state.sessions[&SessionId(0)];
        assert_eq!(session.size, small);
        assert_eq!(session.pane.screen.size(), small);
        assert_eq!(h.requests(0), [PaneRequest::Resize(small)]);
    }
}
