use std::time::Duration;

use flummux_protocol::{CellRun, DetachReason, FrameUpdate};
use tokio::task::JoinHandle;
use tokio::time::timeout;

use flummux_config::Table;

use super::*;
use crate::bindings::KeyTable;
use crate::model::PaneId;
use crate::pty::PaneRequest;
use crate::render::PULSE_TICKS;
use crate::settings::ServerConfig;
use crate::testing::{
    Foreground, ManualClock, Receivers, Spawned, fake_state_running, key_table, test_config,
};

/// Only a guard against hangs: every wait below ends on a condition.
const GUARD: Duration = Duration::from_secs(10);
const SIZE: Size = Size { cols: 20, rows: 5 };
const PANE: PaneId = PaneId(0);

/// A running state task and the ends of its channels the test holds.
struct Rig {
    tx: mpsc::Sender<StateMsg>,
    task: JoinHandle<()>,
    pending: Pending,
    spawned: Spawned,
    receivers: Receivers,
    /// What every pane reports as its foreground process.
    foreground: Foreground,
    /// What the state last reported about pulsing highlights.
    animating: watch::Receiver<bool>,
    /// How many ticks the ticker has passed to the state.
    ticks: Arc<AtomicUsize>,
    /// The clock the state reads input arrival times from.
    clock: ManualClock,
}

impl Rig {
    fn start() -> Rig {
        Rig::start_with(Vec::new())
    }

    /// Starts with `queued` already in the inbox, so the state task finds
    /// them in this order whatever the scheduling.
    fn start_with(queued: Vec<StateMsg>) -> Rig {
        Rig::run(KeyTable::defaults(), queued)
    }

    /// Starts with `keys` as the key table.
    fn start_keyed(keys: KeyTable) -> Rig {
        Rig::run(keys, Vec::new())
    }

    fn run(keys: KeyTable, queued: Vec<StateMsg>) -> Rig {
        let config = ServerConfig {
            keys,
            ..test_config()
        };
        let foreground = Foreground::default();
        let (state, spawned, receivers, clock) =
            fake_state_running(config, 16, Arc::clone(&foreground));
        let (tx, rx) = mpsc::channel(INBOX);
        for msg in queued {
            tx.try_send(msg).expect("inbox has room");
        }
        let pending = Pending::default();
        let (flag, animating) = watch::channel(false);
        let ticks = spawn_counted_ticker(tx.clone(), animating.clone());
        let task = tokio::spawn(run_state(state, rx, pending.clone(), flag, tx.downgrade()));
        Rig {
            tx,
            task,
            pending,
            spawned,
            receivers,
            foreground,
            animating,
            ticks,
            clock,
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
        assert_eq!(recv(&mut rx).await, host_modes(false));
        let first = frame(&mut rx).await;
        assert!(first.full, "the first frame after attaching is full");
        (rx, first)
    }

    /// Connects client `n` and attaches it to a new session `w`.
    async fn create(&self, n: u64) -> mpsc::Receiver<ServerMessage> {
        self.join(n, new_session(true)).await.0
    }

    /// Connects client 1 to a new session and takes the first pane's
    /// request queue.
    async fn create_with_pane(
        &self,
    ) -> (mpsc::Receiver<ServerMessage>, mpsc::Receiver<PaneRequest>) {
        let rx = self.create(1).await;
        (rx, self.pane(PANE))
    }

    /// Like [`Rig::create_with_pane`], then splits the pane left/right and
    /// takes the new pane's request queue too.
    async fn create_split(
        &self,
    ) -> (
        mpsc::Receiver<ServerMessage>,
        mpsc::Receiver<PaneRequest>,
        mpsc::Receiver<PaneRequest>,
    ) {
        let (rx, first) = self.create_with_pane().await;
        self.input(1, b"\x02%").await;
        self.settle().await;
        (rx, first, self.pane(PaneId(1)))
    }

    /// Types `bytes` as client `n`.
    async fn input(&self, n: u64, bytes: &[u8]) {
        self.request(n, ClientMessage::Input(bytes.to_vec())).await;
    }

    /// Takes `pane`'s request queue from the fake spawner.
    fn pane(&self, pane: PaneId) -> mpsc::Receiver<PaneRequest> {
        let mut receivers = self.receivers.lock().unwrap();
        receivers.remove(&pane).expect("pane was spawned")
    }

    /// Waits until the state task has handled everything sent so far (or
    /// has ended): its inbox only regains room as it receives messages,
    /// and it handles each one before it looks at the next.
    async fn settle(&self) {
        while !self.tx.is_closed() && self.tx.capacity() < self.tx.max_capacity() {
            tokio::task::yield_now().await;
        }
    }

    /// Waits for the state task to return on its own: the inbox stays
    /// open, so a closed channel cannot be what ends it.
    async fn ends(self) {
        let finished = timeout(GUARD, self.task).await;
        finished.expect("run_state returns").expect("no panic");
        drop(self.tx);
    }
}

/// Runs the ticker for the state behind `inbox`, passing its ticks on
/// through a tap that counts them.
fn spawn_counted_ticker(
    inbox: mpsc::Sender<StateMsg>,
    animating: watch::Receiver<bool>,
) -> Arc<AtomicUsize> {
    let (tap, mut ticks) = mpsc::channel(INBOX);
    tokio::spawn(tick_while_animating(tap, animating));
    let count = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&count);
    tokio::spawn(async move {
        while let Some(tick) = ticks.recv().await {
            counted.fetch_add(1, Ordering::SeqCst);
            if inbox.send(tick).await.is_err() {
                break;
            }
        }
    });
    count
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

/// What the server tells a client's terminal to report.
fn host_modes(mouse: bool) -> ServerMessage {
    ServerMessage::HostModes {
        mouse,
        focus_events: false,
    }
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

mod cli;
mod clients;
mod keys;
mod lifecycle;
mod message;
mod pulse;
mod reload;
mod session;
