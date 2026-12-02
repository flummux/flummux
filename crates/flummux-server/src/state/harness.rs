//! A state with fake panes, and shorthands for driving it in tests.

use flummux_protocol::{ServerMessage, Size};
use tokio::sync::mpsc;

use super::State;
use crate::command::{Actor, Command, CommandError, Outcome};
use crate::model::{AgentId, ClientId, Pane, PaneId, SessionId};
use crate::policy::Policy;
use crate::pty::PaneRequest;
use crate::testing::{Receivers, Spawned, fake_state};

/// The working directory sessions are created in.
pub(super) const CWD: &str = "/work";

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
        let mut h = Harness::new(Policy::safe(), capacity);
        let rx = h.client(1, 80, 24);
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
