//! A state with fake panes, and shorthands for driving it in tests.

use flummux_protocol::{ServerMessage, Size};
use tokio::sync::mpsc;

use super::State;
use crate::command::{Actor, Axis, Command, CommandError, Outcome};
use crate::model::{AgentId, ClientId, Pane, PaneId, Session, SessionId, Window, WindowId};
use crate::policy::Policy;
use crate::pty::{PaneRequest, SpawnSpec};
use crate::testing::{Receivers, Spawned, fake_state};

/// The working directory sessions are created in.
pub(super) const CWD: &str = "/work";

/// The first panes a test creates, in the order they are created.
pub(super) const P0: PaneId = PaneId(0);
/// See [`P0`].
pub(super) const P1: PaneId = PaneId(1);
/// See [`P0`].
pub(super) const P2: PaneId = PaneId(2);
/// See [`P0`].
pub(super) const P3: PaneId = PaneId(3);

pub(super) struct Harness {
    pub(super) state: State,
    pub(super) spawned: Spawned,
    pub(super) receivers: Receivers,
}

impl Harness {
    pub(super) fn new(policy: Policy, capacity: usize) -> Harness {
        let (state, spawned, receivers) = fake_state(policy, capacity);
        Harness {
            state,
            spawned,
            receivers,
        }
    }

    pub(super) fn safe() -> Harness {
        Harness::new(Policy::safe(), 16)
    }

    /// Client 1 (80x24) attached to session `a`, whose pane queue holds
    /// `capacity` requests. The receiver is client 1's outbox.
    pub(super) fn viewing(capacity: usize) -> (Harness, mpsc::Receiver<ServerMessage>) {
        Harness::viewing_sized(capacity, Size::new(80, 24))
    }

    /// Like [`Harness::viewing`], with each `(pane, axis, focus)` split
    /// then run as a human, in order.
    pub(super) fn viewing_split(
        splits: &[(u32, Axis, bool)],
    ) -> (Harness, mpsc::Receiver<ServerMessage>) {
        let (mut h, rx) = Harness::viewing(16);
        h.splits(splits);
        (h, rx)
    }

    /// Like [`Harness::viewing`], with client 1 at `size`.
    pub(super) fn viewing_sized(
        capacity: usize,
        size: Size,
    ) -> (Harness, mpsc::Receiver<ServerMessage>) {
        let mut h = Harness::new(Policy::safe(), capacity);
        let rx = h.client(1, size.cols, size.rows);
        h.create(Some("a"));
        h.attach(1, Some("a")).unwrap();
        (h, rx)
    }

    pub(super) fn run(&mut self, actor: Actor, cmd: Command) -> Result<Outcome, CommandError> {
        self.state.dispatch(&actor, cmd)
    }

    pub(super) fn create(&mut self, name: Option<&str>) -> Outcome {
        self.run(human(0), new_session(name)).unwrap()
    }

    pub(super) fn client(&mut self, n: u64, cols: u16, rows: u16) -> mpsc::Receiver<ServerMessage> {
        let (tx, rx) = mpsc::channel(8);
        self.state
            .add_client(ClientId(n), tx, Size::new(cols, rows));
        rx
    }

    pub(super) fn attach(&mut self, n: u64, target: Option<&str>) -> Result<Outcome, CommandError> {
        let cmd = Command::AttachClient {
            client: ClientId(n),
            target: target.map(str::to_owned),
        };
        self.run(human(n), cmd)
    }

    pub(super) fn detach(&mut self, n: u64) {
        let cmd = Command::DetachClient {
            client: ClientId(n),
        };
        self.run(human(n), cmd).unwrap();
    }

    pub(super) fn resize(&mut self, n: u64, size: Size) -> Result<Outcome, CommandError> {
        let cmd = Command::ResizeClient {
            client: ClientId(n),
            size,
        };
        self.run(human(n), cmd)
    }

    /// Everything queued for `pane` so far.
    pub(super) fn requests(&self, pane: u32) -> Vec<PaneRequest> {
        let mut receivers = self.receivers.lock().unwrap();
        let rx = receivers.get_mut(&PaneId(pane)).unwrap();
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    }

    /// The live pane `%n`.
    pub(super) fn pane(&self, n: u32) -> &Pane {
        let loc = self.state.locate(PaneId(n)).unwrap();
        &self.state.sessions[&loc.session].windows[&loc.window].panes[&PaneId(n)]
    }

    /// Whether session `$n` has a pane resize waiting to be retried.
    pub(super) fn resize_pending(&self, n: u32) -> bool {
        self.state.sessions[&SessionId(n)].resize_pending
    }

    /// Session `$n`.
    pub(super) fn session(&self, n: u32) -> &Session {
        &self.state.sessions[&SessionId(n)]
    }

    /// The window `%pane` is in.
    pub(super) fn window_of(&self, pane: u32) -> &Window {
        let loc = self.state.locate(PaneId(pane)).unwrap();
        &self.state.sessions[&loc.session].windows[&loc.window]
    }

    /// The active and last active pane of the window `%pane` is in.
    pub(super) fn focus_of(&self, pane: u32) -> (PaneId, Option<PaneId>) {
        let window = self.window_of(pane);
        (window.active, window.last_active)
    }

    /// The window `%pane` is in, for changing.
    pub(super) fn window_of_mut(&mut self, pane: u32) -> &mut Window {
        let loc = self.state.locate(PaneId(pane)).unwrap();
        self.state
            .sessions
            .get_mut(&loc.session)
            .unwrap()
            .windows
            .get_mut(&loc.window)
            .unwrap()
    }

    /// Exits `pane`, asserting that session `$0` survives, and returns the
    /// session's active window afterwards.
    pub(super) fn active_after_exit(&mut self, pane: PaneId) -> WindowId {
        assert!(!self.state.pane_exited(pane), "session $0 ended");
        self.session(0).active
    }

    /// The most recent spawn: pane, what it runs and its size.
    pub(super) fn last_spawn(&self) -> (PaneId, SpawnSpec, Size) {
        self.spawned.lock().unwrap().last().cloned().unwrap()
    }

    /// Asserts agent `n` may type into `%pane` and agent `n + 1` may not.
    pub(super) fn assert_agent_owns(&mut self, n: u64, pane: u32) {
        assert!(self.run(agent(n), type_into(pane)).is_ok());
        assert!(matches!(
            self.run(agent(n + 1), type_into(pane)),
            Err(CommandError::Denied(_))
        ));
    }

    /// Runs each `(pane, axis, focus)` split as a human, in order.
    pub(super) fn splits(&mut self, splits: &[(u32, Axis, bool)]) {
        for &(pane, axis, focus) in splits {
            self.split(pane, axis, focus);
        }
    }

    /// Splits `%pane` as a human, expecting success.
    pub(super) fn split(&mut self, pane: u32, axis: Axis, focus: bool) -> PaneId {
        match self.run(human(0), split(pane, axis, focus)) {
            Ok(Outcome::PaneCreated { pane }) => pane,
            other => panic!("split failed: {other:?}"),
        }
    }

    /// Opens a window in session `$n` as a human, expecting success.
    pub(super) fn new_window(&mut self, n: u32, focus: bool) -> (WindowId, PaneId) {
        match self.run(human(0), new_window(n, focus)) {
            Ok(Outcome::WindowCreated { window, pane }) => (window, pane),
            other => panic!("new-window failed: {other:?}"),
        }
    }
}

/// Every message queued for a client so far.
pub(super) fn drain(rx: &mut mpsc::Receiver<ServerMessage>) -> Vec<ServerMessage> {
    std::iter::from_fn(|| rx.try_recv().ok()).collect()
}

/// A human at client `n`.
pub(super) fn human(n: u64) -> Actor {
    Actor::Human {
        client: ClientId(n),
    }
}

/// Agent `n`, not running inside a pane.
pub(super) fn agent(n: u64) -> Actor {
    Actor::Agent {
        id: AgentId(n),
        origin_pane: None,
    }
}

/// Creates an 80x24 session running the default command in [`CWD`].
pub(super) fn new_session(name: Option<&str>) -> Command {
    Command::NewSession {
        name: name.map(str::to_owned),
        command: None,
        cwd: Some(CWD.into()),
        size: Size::new(80, 24),
    }
}

/// Types `x` into `%pane`.
pub(super) fn type_into(pane: u32) -> Command {
    Command::SendInput {
        pane: PaneId(pane),
        bytes: b"x".to_vec(),
    }
}

/// The session name a create or attach reported.
pub(super) fn session_name(outcome: &Outcome) -> &str {
    match outcome {
        Outcome::SessionCreated { name, .. } | Outcome::Attached { name, .. } => name,
        other => panic!("unexpected outcome {other:?}"),
    }
}

/// Splits `%pane` along `axis`, running the default command.
pub(super) fn split(pane: u32, axis: Axis, focus: bool) -> Command {
    Command::SplitPane {
        pane: PaneId(pane),
        axis,
        command: None,
        cwd: None,
        focus,
    }
}

/// Opens a window in session `$session`, running the default command.
pub(super) fn new_window(session: u32, focus: bool) -> Command {
    Command::NewWindow {
        session: SessionId(session),
        command: None,
        cwd: None,
        focus,
    }
}
