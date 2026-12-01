//! The state actor: one task owns the [`State`] and handles every client
//! request and pane event in turn, so the state needs no locks.

use flummux_protocol::{ClientMessage, ServerMessage, Size};
use tokio::sync::mpsc;

use crate::command::{Actor, Command, CommandError, Outcome};
use crate::keys::InputAction;
use crate::model::ClientId;
use crate::policy::Policy;
use crate::pty::{PaneEvent, PtySpawner};
use crate::state::State;

/// How many messages may queue for the state task.
pub(crate) const INBOX: usize = 1024;
/// How many messages may queue for one client before frames are dropped.
pub(crate) const OUTBOX: usize = 64;
/// How many pane events may queue before pane readers wait.
const PANE_EVENTS: usize = 64;

/// Something for the state task to handle.
#[derive(Debug)]
pub(crate) enum StateMsg {
    /// A client finished its handshake. Sent only after a successful one.
    ClientConnected {
        /// The client's id.
        client: ClientId,
        /// Its outbox, of capacity [`OUTBOX`]. Only ever `try_send` to it.
        tx: mpsc::Sender<ServerMessage>,
    },
    /// A client sent a request.
    ClientRequest {
        /// Who sent it.
        client: ClientId,
        /// What it says.
        msg: ClientMessage,
    },
    /// A client's connection ended.
    ClientGone {
        /// Who left.
        client: ClientId,
    },
    /// A pane printed something or exited.
    Pane(PaneEvent),
    /// The server is stopping.
    Shutdown,
}

/// What the loop does after handling a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flow {
    /// Keep going.
    Continue,
    /// A client or session went away; stop if nothing is left.
    Removed,
    /// Stop now.
    Stop,
}

/// Runs the state until it is empty or told to shut down.
///
/// The server only exits when an event leaves the state empty, never merely
/// because it starts empty: the first client connects after the loop starts.
pub(crate) async fn run_state(mut state: State, mut rx: mpsc::Receiver<StateMsg>) {
    while let Some(msg) = rx.recv().await {
        let flow = state.handle(msg);
        // Rendering can find closed outboxes and remove those clients too.
        let dropped = state.render_dirty();
        let removed = flow == Flow::Removed || dropped;
        if flow == Flow::Stop || (removed && state.is_empty()) {
            return;
        }
    }
}

/// A state whose panes run on real PTYs and report to `inbox`, for
/// [`run_state`] to consume.
pub(crate) fn pty_state(
    policy: Policy,
    default_command: Vec<String>,
    pane_env: Vec<(String, String)>,
    inbox: &mpsc::Sender<StateMsg>,
) -> State {
    let spawner = PtySpawner::new(forward_pane_events(inbox.clone()));
    State::new(policy, Box::new(spawner), default_command, pane_env)
}

/// A channel for pane events whose contents are passed on to the state in
/// order. It waits when the state's inbox is full, so a pane printing faster
/// than the state can keep up is slowed down rather than buffered without
/// bound. The state never sends to panes on this path, so it cannot stall.
fn forward_pane_events(inbox: mpsc::Sender<StateMsg>) -> mpsc::Sender<PaneEvent> {
    let (tx, mut rx) = mpsc::channel(PANE_EVENTS);
    tokio::spawn(async move {
        while let Some(event) = rx.recv().await {
            if inbox.send(StateMsg::Pane(event)).await.is_err() {
                break;
            }
        }
    });
    tx
}

/// The actor a client's requests run as.
fn human(client: ClientId) -> Actor {
    Actor::Human { client }
}

/// The reply a client gets for a successful command, if any.
fn reply(outcome: Outcome) -> Option<ServerMessage> {
    match outcome {
        Outcome::SessionCreated { name, .. } => Some(ServerMessage::SessionCreated { name }),
        Outcome::Attached { name, .. } => Some(ServerMessage::Attached { name }),
        Outcome::Detached | Outcome::Resized | Outcome::InputSent => None,
    }
}

impl State {
    /// Handles one message. Nothing a client or pane sends can make this
    /// fail: problems are replied to or logged.
    fn handle(&mut self, msg: StateMsg) -> Flow {
        match msg {
            StateMsg::ClientConnected { client, tx } => {
                // A placeholder until the client attaches with its real size.
                self.add_client(client, tx, Size::new(80, 24));
                Flow::Continue
            }
            StateMsg::ClientRequest { client, msg } => {
                self.client_request(client, msg);
                Flow::Continue
            }
            StateMsg::ClientGone { client } => {
                // Only a removal may end the server: an unregistered client
                // leaving must not stop a server that has just started.
                if !self.has_client(client) {
                    tracing::debug!(%client, "unknown client gone");
                    return Flow::Continue;
                }
                self.remove_client(client);
                Flow::Removed
            }
            StateMsg::Pane(PaneEvent::Output { pane, bytes }) => {
                self.pane_output(pane, &bytes);
                Flow::Continue
            }
            StateMsg::Pane(PaneEvent::Exited { pane }) => {
                if self.pane_exited(pane) {
                    Flow::Removed
                } else {
                    Flow::Continue
                }
            }
            StateMsg::Shutdown => {
                self.notify_shutdown();
                Flow::Stop
            }
        }
    }

    /// Translates a client request into commands and replies with the
    /// result.
    fn client_request(&mut self, client: ClientId, msg: ClientMessage) {
        // A request can arrive after its client was removed (for example
        // when its outbox was found closed); it must not act for nobody.
        if !self.has_client(client) {
            tracing::debug!(%client, "request from an unknown client ignored");
            return;
        }
        let result = match msg {
            ClientMessage::Hello { .. } => Ok(Some(ServerMessage::Error {
                message: "unexpected hello: the handshake is already done".to_owned(),
            })),
            ClientMessage::NewSession {
                name,
                command,
                cwd,
                size,
                attach,
            } => self.new_session_request(client, name, command, cwd, size, attach),
            ClientMessage::AttachSession { target, size } => {
                self.attach_request(client, target, size)
            }
            ClientMessage::Input(bytes) => self.input(client, &bytes).map(|()| None),
            ClientMessage::Resize(size) => {
                let size = Size::new(size.cols, size.rows);
                let cmd = Command::ResizeClient { client, size };
                self.dispatch(&human(client), cmd).map(reply)
            }
        };
        match result {
            Ok(Some(msg)) => self.send_to(client, msg),
            Ok(None) => {}
            Err(err) => {
                let message = err.to_string();
                self.send_to(client, ServerMessage::Error { message });
            }
        }
    }

    /// Creates a session and, if asked, attaches the client to it. The reply
    /// is `Attached` when attaching and `SessionCreated` otherwise.
    fn new_session_request(
        &mut self,
        client: ClientId,
        name: Option<String>,
        command: Option<Vec<String>>,
        cwd: Option<std::path::PathBuf>,
        size: Size,
        attach: bool,
    ) -> Result<Option<ServerMessage>, CommandError> {
        let size = Size::new(size.cols, size.rows);
        let cmd = Command::NewSession {
            name,
            command,
            cwd,
            size,
        };
        let outcome = self.dispatch(&human(client), cmd)?;
        let Outcome::SessionCreated { name, .. } = outcome else {
            return Ok(reply(outcome));
        };
        if !attach {
            return Ok(Some(ServerMessage::SessionCreated { name }));
        }
        self.attach_request(client, Some(name), size)
    }

    /// Records the client's real size, then attaches it, so the session is
    /// sized for it before its first frame.
    fn attach_request(
        &mut self,
        client: ClientId,
        target: Option<String>,
        size: Size,
    ) -> Result<Option<ServerMessage>, CommandError> {
        let size = Size::new(size.cols, size.rows);
        self.dispatch(&human(client), Command::ResizeClient { client, size })?;
        let outcome = self.dispatch(&human(client), Command::AttachClient { client, target })?;
        Ok(reply(outcome))
    }

    /// Runs input through the client's prefix decoder and acts on each key
    /// in order, so bytes typed after a detach go nowhere.
    fn input(&mut self, client: ClientId, bytes: &[u8]) -> Result<(), CommandError> {
        for action in self.feed_keys(client, bytes) {
            let cmd = match action {
                InputAction::Forward(bytes) => match self.attached_pane(client) {
                    Some(pane) => Command::SendInput { pane, bytes },
                    None => continue,
                },
                InputAction::Detach => Command::DetachClient { client },
            };
            self.dispatch(&human(client), cmd)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use flummux_protocol::{CellRun, DetachReason, FrameUpdate};
    use tokio::task::JoinHandle;
    use tokio::time::timeout;

    use super::*;
    use crate::model::PaneId;
    use crate::policy::Policy;
    use crate::pty::PaneRequest;
    use crate::testing::{Receivers, Spawned, fake_state};

    /// Only a guard against hangs: every wait below ends on a condition.
    const GUARD: Duration = Duration::from_secs(10);
    const SIZE: Size = Size { cols: 20, rows: 5 };
    const PANE: PaneId = PaneId(0);

    /// A running state task and the ends of its channels the test holds.
    struct Rig {
        tx: mpsc::Sender<StateMsg>,
        task: JoinHandle<()>,
        spawned: Spawned,
        receivers: Receivers,
    }

    impl Rig {
        fn start() -> Rig {
            let (state, spawned, receivers) = fake_state(Policy::safe(), 16);
            let (tx, rx) = mpsc::channel(INBOX);
            let task = tokio::spawn(run_state(state, rx));
            Rig {
                tx,
                task,
                spawned,
                receivers,
            }
        }

        async fn send(&self, msg: StateMsg) {
            self.tx.send(msg).await.expect("state task is running");
        }

        async fn connect(&self, n: u64, capacity: usize) -> mpsc::Receiver<ServerMessage> {
            let (tx, rx) = mpsc::channel(capacity);
            let client = ClientId(n);
            self.send(StateMsg::ClientConnected { client, tx }).await;
            rx
        }

        async fn request(&self, n: u64, msg: ClientMessage) {
            let client = ClientId(n);
            self.send(StateMsg::ClientRequest { client, msg }).await;
        }

        async fn output(&self, bytes: &[u8]) {
            let bytes = bytes.to_vec();
            self.send(StateMsg::Pane(PaneEvent::Output { pane: PANE, bytes }))
                .await;
        }

        /// Connects client `n`, sends `join` and checks it is attached with a
        /// full first frame, which is returned.
        async fn join(
            &self,
            n: u64,
            join: ClientMessage,
        ) -> (mpsc::Receiver<ServerMessage>, FrameUpdate) {
            let mut rx = self.connect(n, OUTBOX).await;
            self.request(n, join).await;
            let name = "w".to_owned();
            assert_eq!(recv(&mut rx).await, ServerMessage::Attached { name });
            let first = frame(&mut rx).await;
            assert!(first.full, "the first frame after attaching is full");
            (rx, first)
        }

        /// Connects client `n` and attaches it to a new session `w`.
        async fn create(&self, n: u64) -> mpsc::Receiver<ServerMessage> {
            self.join(n, new_session(true)).await.0
        }

        /// Takes `pane`'s request queue from the fake spawner.
        fn pane(&self, pane: PaneId) -> mpsc::Receiver<PaneRequest> {
            let mut receivers = self.receivers.lock().unwrap();
            receivers.remove(&pane).expect("pane was spawned")
        }

        /// Waits for the state task to return on its own: the inbox stays
        /// open, so a closed channel cannot be what ends it.
        async fn ends(self) {
            let finished = timeout(GUARD, self.task).await;
            finished.expect("run_state returns").expect("no panic");
            drop(self.tx);
        }
    }

    fn new_session(attach: bool) -> ClientMessage {
        ClientMessage::NewSession {
            name: Some("w".into()),
            command: None,
            cwd: None,
            size: SIZE,
            attach,
        }
    }

    fn attach_session(target: &str, size: Size) -> ClientMessage {
        ClientMessage::AttachSession {
            target: Some(target.into()),
            size,
        }
    }

    async fn recv(rx: &mut mpsc::Receiver<ServerMessage>) -> ServerMessage {
        let msg = timeout(GUARD, rx.recv()).await.expect("message in time");
        msg.expect("outbox open")
    }

    async fn frame(rx: &mut mpsc::Receiver<ServerMessage>) -> FrameUpdate {
        match recv(rx).await {
            ServerMessage::Frame(update) => update,
            other => panic!("expected a frame, got {other:?}"),
        }
    }

    /// The next bytes written to a pane, skipping resizes.
    async fn next_write(rx: &mut mpsc::Receiver<PaneRequest>) -> Vec<u8> {
        loop {
            let request = timeout(GUARD, rx.recv()).await.expect("request in time");
            match request.expect("pane queue open") {
                PaneRequest::Write(bytes) => return bytes,
                PaneRequest::Resize(_) => {}
            }
        }
    }

    fn text(run: &CellRun) -> String {
        run.cells.iter().map(|c| c.ch).collect()
    }

    #[tokio::test]
    async fn new_session_attach_replies_and_sends_full_frame() {
        let rig = Rig::start();
        let (_rx, first) = rig.join(1, new_session(true)).await;
        assert_eq!(first.size, SIZE);
        assert_eq!(first.runs.len(), usize::from(SIZE.rows));
        // The pane starts at the client's size, not the placeholder.
        assert_eq!(rig.spawned.lock().unwrap()[0].2, SIZE);
    }

    #[tokio::test]
    async fn pane_output_reaches_attached_client_as_diff() {
        let rig = Rig::start();
        let mut rx = rig.create(1).await;
        rig.output(b"hi").await;
        let update = frame(&mut rx).await;
        assert!(!update.full);
        assert!(update.runs.iter().any(|r| text(r).contains("hi")));
    }

    #[tokio::test]
    async fn terminal_replies_go_back_to_the_pane() {
        let rig = Rig::start();
        let _rx = rig.create(1).await;
        let mut pane = rig.pane(PANE);
        rig.output(b"\x1b[6n").await;
        assert_eq!(next_write(&mut pane).await, b"\x1b[1;1R");
    }

    #[tokio::test]
    async fn prefix_d_from_client_detaches_it() {
        let rig = Rig::start();
        let mut rx = rig.create(1).await;
        rig.request(1, ClientMessage::Input(b"\x02d".to_vec()))
            .await;
        let reason = DetachReason::Requested;
        assert_eq!(recv(&mut rx).await, ServerMessage::Detached { reason });
    }

    #[tokio::test]
    async fn input_is_forwarded_to_the_pane() {
        let rig = Rig::start();
        let _rx = rig.create(1).await;
        let mut pane = rig.pane(PANE);
        // A client that is not attached has nowhere to type, so its input is
        // dropped and the first write is client 1's.
        let _idle = rig.connect(2, OUTBOX).await;
        rig.request(2, ClientMessage::Input(b"x".to_vec())).await;
        rig.request(1, ClientMessage::Input(b"ls\r".to_vec())).await;
        assert_eq!(next_write(&mut pane).await, b"ls\r");
    }

    #[tokio::test]
    async fn stalled_client_gets_full_redraw_and_does_not_block_others() {
        let rig = Rig::start();
        let mut a = rig.create(1).await;
        let (mut b, _) = rig.join(2, attach_session("w", SIZE)).await;
        // A is never drained while 200 changes go out; B sees every one.
        for _ in 0..200 {
            rig.output(b"x").await;
            assert!(!frame(&mut b).await.full);
        }
        let backlog: Vec<_> = std::iter::from_fn(|| a.try_recv().ok()).collect();
        assert_eq!(backlog.len(), OUTBOX);
        assert!(matches!(&backlog[0], ServerMessage::Frame(f) if !f.full));
        rig.output(b"y").await;
        assert!(
            frame(&mut a).await.full,
            "first frame after the gap is full"
        );
        assert!(!frame(&mut b).await.full);
    }

    #[tokio::test]
    async fn shrinking_a_session_redraws_every_attached_client() {
        let rig = Rig::start();
        let mut a = rig.create(1).await;
        let small = Size::new(10, 3);
        let _b = rig.join(2, attach_session("w", small)).await;
        rig.output(b"z").await;
        let update = frame(&mut a).await;
        assert!(update.full, "a diff could leave the old layout's cells");
        assert_eq!(update.size, SIZE);
    }

    #[tokio::test]
    async fn pane_exit_detaches_with_session_exited_and_loop_ends_when_empty() {
        let rig = Rig::start();
        let mut rx = rig.create(1).await;
        rig.send(StateMsg::Pane(PaneEvent::Exited { pane: PANE }))
            .await;
        let reason = DetachReason::SessionExited;
        assert_eq!(recv(&mut rx).await, ServerMessage::Detached { reason });
        // The client is still connected, so the loop is still running.
        rig.send(StateMsg::ClientGone {
            client: ClientId(1),
        })
        .await;
        rig.ends().await;
    }

    #[tokio::test]
    async fn closed_outbox_is_treated_as_client_gone() {
        let rig = Rig::start();
        drop(rig.create(1).await);
        // Rendering finds the outbox closed and forgets the client, so ending
        // the session leaves nothing and the loop returns.
        rig.output(b"x").await;
        rig.send(StateMsg::Pane(PaneEvent::Exited { pane: PANE }))
            .await;
        rig.ends().await;
    }

    #[tokio::test]
    async fn command_errors_are_reported_not_fatal() {
        let rig = Rig::start();
        let mut rx = rig.connect(1, OUTBOX).await;
        // A request from a client that is not registered does nothing.
        rig.request(9, new_session(false)).await;
        rig.request(1, new_session(false)).await;
        let name = "w".to_owned();
        assert_eq!(recv(&mut rx).await, ServerMessage::SessionCreated { name });
        rig.request(1, attach_session("nope", SIZE)).await;
        let message = "can't find session: nope".to_owned();
        assert_eq!(recv(&mut rx).await, ServerMessage::Error { message });
        rig.request(1, ClientMessage::Hello { version: 1 }).await;
        assert!(matches!(recv(&mut rx).await, ServerMessage::Error { .. }));
        // Still running: the session is there to attach to.
        rig.request(1, attach_session("w", SIZE)).await;
        let name = "w".to_owned();
        assert_eq!(recv(&mut rx).await, ServerMessage::Attached { name });
        assert_eq!(rig.spawned.lock().unwrap().len(), 1);
    }

    /// Stalls client 1 (its outbox fills with frames it never reads), sends
    /// `event`, then drains the backlog and asserts the outbox is closed: the
    /// server dropped the client rather than leaving it connected with its
    /// `Detached` lost.
    async fn stalled_client_after(event: StateMsg) -> Rig {
        let rig = Rig::start();
        let mut rx = rig.create(1).await;
        for _ in 0..OUTBOX {
            rig.output(b"x").await;
        }
        rig.send(event).await;
        for _ in 0..OUTBOX {
            assert!(matches!(recv(&mut rx).await, ServerMessage::Frame(_)));
        }
        let end = timeout(GUARD, rx.recv()).await.expect("outbox closes");
        assert_eq!(end, None);
        rig
    }

    /// Connects client `n`, sends `msg` and checks the reply.
    async fn assert_new_client_reply(rig: &Rig, n: u64, msg: ClientMessage, reply: ServerMessage) {
        let mut rx = rig.connect(n, OUTBOX).await;
        rig.request(n, msg).await;
        assert_eq!(recv(&mut rx).await, reply);
    }

    #[tokio::test]
    async fn stalled_client_is_dropped_when_its_session_exits() {
        stalled_client_after(StateMsg::Pane(PaneEvent::Exited { pane: PANE })).await;
    }

    #[tokio::test]
    async fn stalled_client_is_dropped_when_it_detaches() {
        let client = ClientId(1);
        let msg = ClientMessage::Input(b"\x02d".to_vec());
        let rig = stalled_client_after(StateMsg::ClientRequest { client, msg }).await;
        // The session outlives its last viewer.
        let name = "w".to_owned();
        let attached = ServerMessage::Attached { name };
        assert_new_client_reply(&rig, 2, attach_session("w", SIZE), attached).await;
    }

    #[tokio::test]
    async fn unknown_client_gone_does_not_end_an_empty_server() {
        let rig = Rig::start();
        // Nothing was removed, so the empty state is still the startup state.
        rig.send(StateMsg::ClientGone {
            client: ClientId(7),
        })
        .await;
        let name = "w".to_owned();
        let created = ServerMessage::SessionCreated { name };
        assert_new_client_reply(&rig, 1, new_session(false), created).await;
    }

    #[tokio::test]
    async fn shutdown_notifies_clients() {
        let rig = Rig::start();
        let mut rx = rig.create(1).await;
        rig.send(StateMsg::Shutdown).await;
        let reason = DetachReason::ServerExiting;
        assert_eq!(recv(&mut rx).await, ServerMessage::Detached { reason });
        rig.ends().await;
    }
}
