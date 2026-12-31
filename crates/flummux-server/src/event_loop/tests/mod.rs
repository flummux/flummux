use std::collections::BTreeSet;
use std::time::Duration;

use flummux_protocol::{
    CellRun, ClientEnvironment, DetachReason, FrameUpdate, HostTerminal, MouseReport, NewSession,
    ServerMessage, Size,
};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::timeout;

use flummux_config::Table;

use super::*;
use crate::bindings::KeyTable;
use crate::clock::Clock;
use crate::model::{PaneExit, PaneId};
use crate::outbox::{self, OutboxReceiver};
use crate::pty::{INPUT_BACKLOG, NextRead, SpawnSpec};
use crate::render::PULSE_TICKS;
use crate::screen::FEED_BUDGET;
use crate::settings::ServerConfig;
use crate::state::Limits;
use crate::testing::{
    FakePane, Foreground, ManualClock, Receivers, SpawnControl, Spawned, connected, fake_state,
    fake_state_controlled, key_table, line_config, test_config,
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
    /// Steers the fake spawner's starts.
    control: SpawnControl,
    /// Where the state posts the results of work done off its task. Kept
    /// here so the state can always post them.
    _results: mpsc::Sender<StateMsg>,
    /// Kept here so the state's status runs are not stopped.
    _runs: crate::job::RunsStop,
    /// The panes whose start results have reached the state's inbox.
    reported: watch::Receiver<BTreeSet<PaneId>>,
}

impl Rig {
    fn start() -> Rig {
        Rig::start_with(Vec::new())
    }

    /// Starts with `queued` already in the inbox, so the state task finds
    /// them in this order whatever the scheduling.
    fn start_with(queued: Vec<StateMsg>) -> Rig {
        Rig::run(KeyTable::defaults(), queued, INPUT_BACKLOG, FEED_BUDGET)
    }

    /// Like [`Rig::start_with`], with pane output fed `feed_budget` cells
    /// per turn.
    fn start_budgeted(queued: Vec<StateMsg>, feed_budget: usize) -> Rig {
        Rig::run(KeyTable::defaults(), queued, INPUT_BACKLOG, feed_budget)
    }

    /// Starts with `keys` as the key table.
    fn start_keyed(keys: KeyTable) -> Rig {
        Rig::run(keys, Vec::new(), INPUT_BACKLOG, FEED_BUDGET)
    }

    /// Like [`Rig::start_keyed`], with messages shown as a line.
    fn start_with_lines(keys: KeyTable) -> Rig {
        Rig::start_configured(ServerConfig {
            keys,
            ..line_config()
        })
    }

    /// Starts with panes whose input backlogs hold `backlog_bytes` bytes.
    fn start_with_backlog_bytes(backlog_bytes: usize) -> Rig {
        Rig::run(KeyTable::defaults(), Vec::new(), backlog_bytes, FEED_BUDGET)
    }

    /// Starts a server configured by `config`.
    fn start_configured(config: ServerConfig) -> Rig {
        Rig::run_configured(config, Vec::new(), INPUT_BACKLOG, FEED_BUDGET)
    }

    fn run(keys: KeyTable, queued: Vec<StateMsg>, backlog_bytes: usize, feed_budget: usize) -> Rig {
        let config = ServerConfig {
            keys,
            ..test_config()
        };
        Rig::run_configured(config, queued, backlog_bytes, feed_budget)
    }

    fn run_configured(
        config: ServerConfig,
        queued: Vec<StateMsg>,
        backlog_bytes: usize,
        feed_budget: usize,
    ) -> Rig {
        let foreground = Foreground::default();
        let control = SpawnControl::default();
        let (state, spawned, receivers, clock) =
            fake_state_controlled(config, backlog_bytes, foreground.clone(), control.clone());
        let (tx, rx) = mpsc::channel(INBOX);
        for msg in queued {
            tx.try_send(msg).expect("inbox has room");
        }
        let pending = Pending::default();
        let (flag, animating) = watch::channel(false);
        let ticks = spawn_counted_ticker(tx.clone(), animating.clone());
        let state = state.with_limits(Limits {
            feed_budget,
            input_backlog: backlog_bytes,
            ..Limits::default()
        });
        let (results, reported) = spawn_reporting_tap(tx.clone());
        let (stop_runs, runs) = crate::job::runs();
        let outlet = Outlet {
            inbox: results.downgrade(),
            runs,
        };
        let task = tokio::spawn(run_state(state, rx, pending.clone(), flag, outlet));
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
            control,
            _results: results,
            _runs: stop_runs,
            reported,
        }
    }

    async fn send(&self, msg: StateMsg) {
        self.tx.send(msg).await.expect("state task is running");
    }

    /// Connects client `n` through an outbox that keeps every frame: what a
    /// client that reads each frame at once would see.
    async fn connect(&self, n: u64, capacity: usize) -> OutboxReceiver {
        self.register(n, outbox::recording(capacity)).await
    }

    /// Connects client `n` through the outbox a real connection has, where a
    /// frame not taken yet is replaced by the next.
    async fn connect_real(&self, n: u64, capacity: usize) -> OutboxReceiver {
        self.register(n, outbox::channel(capacity)).await
    }

    /// Connects client `n` through a real outbox and has it create session
    /// `w` and attach to it, reading nothing.
    async fn create_unread(&self, n: u64) -> OutboxReceiver {
        let rx = self.connect_real(n, OUTBOX).await;
        self.request(n, new_session(true)).await;
        rx
    }

    /// Registers client `n` with the sending end of `outbox` and returns the
    /// receiving end.
    async fn register(&self, n: u64, outbox: (OutboxSender, OutboxReceiver)) -> OutboxReceiver {
        let (tx, rx) = outbox;
        let client = ClientId(n);
        self.send(connected(client, tx)).await;
        rx
    }

    /// Connects client `n` and sends it `msg`.
    async fn connect_with(&self, n: u64, msg: ClientMessage) -> OutboxReceiver {
        let rx = self.connect(n, OUTBOX).await;
        self.request(n, msg).await;
        rx
    }

    async fn request(&self, n: u64, msg: ClientMessage) {
        let client = ClientId(n);
        self.send(StateMsg::ClientRequest { client, msg }).await;
    }

    async fn output(&self, bytes: &[u8]) {
        self.output_to(PANE, bytes).await;
    }

    /// Sends `bytes` as one read of `pane`'s output.
    async fn output_to(&self, pane: PaneId, bytes: &[u8]) {
        let bytes = bytes.to_vec();
        let next = NextRead::new().0;
        self.send(StateMsg::Pane(PaneEvent::Output { pane, bytes, next }))
            .await;
    }

    /// Connects client `n`, sends `join` and checks it is attached with a
    /// full first frame, which is returned.
    async fn join(&self, n: u64, join: ClientMessage) -> (OutboxReceiver, FrameUpdate) {
        let mut rx = self.connect_with(n, join).await;
        let first = first_frame(&mut rx).await;
        (rx, first)
    }

    /// Connects client `n` and attaches it to a new session `w`.
    async fn create(&self, n: u64) -> OutboxReceiver {
        self.join(n, new_session(true)).await.0
    }

    /// Connects client `n` and has it make session `w` without attaching to
    /// it, checking it is told the session was created.
    async fn create_detached(&self, n: u64) -> OutboxReceiver {
        let mut rx = self.connect(n, OUTBOX).await;
        self.request(n, new_session(false)).await;
        assert_eq!(recv(&mut rx).await, created("w"));
        rx
    }

    /// A running state with client 1 attached to a new session `w`, and
    /// client 1's outbox.
    async fn with_viewer() -> (Rig, OutboxReceiver) {
        let rig = Rig::start();
        let viewer = rig.create(1).await;
        (rig, viewer)
    }

    /// A running state with session `w`, whose maker, client 1, has left.
    async fn with_session_left_alone() -> Rig {
        let rig = Rig::start();
        let _rx = rig.create_detached(1).await;
        let client = ClientId(1);
        rig.send(StateMsg::ClientGone { client }).await;
        rig
    }

    /// Connects client 1 to a new session and takes the first pane's
    /// writer end.
    async fn create_with_pane(&self) -> (OutboxReceiver, FakePane) {
        let rx = self.create(1).await;
        (rx, self.pane(PANE).await)
    }

    /// Like [`Rig::create_with_pane`], then splits the pane left/right and
    /// takes the new pane's writer end too.
    async fn create_split(&self) -> (OutboxReceiver, FakePane, FakePane) {
        let (rx, first) = self.create_with_pane().await;
        self.input(1, b"\x02%").await;
        (rx, first, self.pane(PaneId(1)).await)
    }

    /// Types `bytes` as client `n`.
    async fn input(&self, n: u64, bytes: &[u8]) {
        self.request(n, ClientMessage::Input(bytes.to_vec())).await;
    }

    /// Takes `pane`'s writer end from the fake spawner, once the state has
    /// handled the result of its start.
    async fn pane(&self, pane: PaneId) -> FakePane {
        let mut reported = self.reported.clone();
        let started = timeout(GUARD, reported.wait_for(|panes| panes.contains(&pane))).await;
        drop(
            started
                .expect("the start was reported in time")
                .expect("the tap runs"),
        );
        self.settle().await;
        let mut receivers = self.receivers.lock().unwrap();
        receivers.remove(&pane).expect("pane was spawned")
    }

    /// Every spawn the fake was asked for, once there are `n`.
    async fn spawns(&self, n: usize) -> Vec<(PaneId, SpawnSpec, Size)> {
        let waited = timeout(GUARD, self.control.recorded(n)).await;
        waited.expect("the panes' processes started in time");
        self.spawned.lock().unwrap().clone()
    }

    /// Holds the next pane start until the returned sender sends or drops.
    fn hold_next_spawn(&self) -> std::sync::mpsc::Sender<()> {
        self.control.hold_next()
    }

    /// Fails the next pane start.
    fn fail_next_spawn(&self) {
        self.control.fail_next();
    }

    /// Waits until the state task has handled everything sent so far (or
    /// has ended): its inbox only regains room as it receives messages,
    /// and it handles each one before it looks at the next.
    async fn settle(&self) {
        while !self.tx.is_closed() && self.tx.capacity() < self.tx.max_capacity() {
            tokio::task::yield_now().await;
        }
    }

    /// Sends that client `n` left, then waits for the state task to return
    /// on its own.
    async fn ends_once_gone(self, n: u64) {
        let client = ClientId(n);
        self.send(StateMsg::ClientGone { client }).await;
        self.ends().await;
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

/// A channel for the results of work done off the state task, passed on to
/// `inbox` in order, and the panes whose start results it has passed on.
fn spawn_reporting_tap(
    inbox: mpsc::Sender<StateMsg>,
) -> (mpsc::Sender<StateMsg>, watch::Receiver<BTreeSet<PaneId>>) {
    let (tap, mut results) = mpsc::channel(INBOX);
    let (passed, reported) = watch::channel(BTreeSet::new());
    tokio::spawn(async move {
        while let Some(result) = results.recv().await {
            let started = match &result {
                StateMsg::PaneStarted { pane, .. } => Some(*pane),
                _ => None,
            };
            if inbox.send(result).await.is_err() {
                break;
            }
            if let Some(pane) = started {
                passed.send_modify(|panes| {
                    panes.insert(pane);
                });
            }
        }
    });
    (tap, reported)
}

/// Everything queued for `rx` now.
fn queued(rx: &mut OutboxReceiver) -> Vec<ServerMessage> {
    std::iter::from_fn(|| rx.try_recv().ok()).collect()
}

/// Splits what was queued for a client that attached to session `w` and
/// has read nothing since: the one frame waiting after the replies to
/// attaching, and whatever comes after it.
fn waiting_frame(told: &[ServerMessage]) -> (&FrameUpdate, &[ServerMessage]) {
    let [
        ServerMessage::Attached { .. },
        ServerMessage::HostModes { .. },
        ServerMessage::Frame(latest),
        rest @ ..,
    ] = told
    else {
        panic!("one frame after the replies to attaching: {told:?}");
    };
    (latest, rest)
}

/// Checks `rx` is told it is attached to session `w` and returns the full
/// first frame that follows.
async fn first_frame(rx: &mut OutboxReceiver) -> FrameUpdate {
    let name = "w".to_owned();
    assert_eq!(recv(rx).await, ServerMessage::Attached { name });
    assert_eq!(recv(rx).await, host_modes(MouseReport::Off));
    let first = frame(rx).await;
    assert!(first.full, "the first frame after attaching is full");
    first
}

/// `pane`'s process exited with status 0.
pub(super) fn process_exit(pane: PaneId) -> StateMsg {
    StateMsg::Pane(PaneEvent::Exited {
        pane,
        exit: PaneExit::Status(0),
    })
}

fn new_session(attach: bool) -> ClientMessage {
    ClientMessage::NewSession(NewSession {
        name: Some("w".into()),
        attach: attach.then(|| terminal(SIZE)),
        ..NewSession::default()
    })
}

/// `new -d`: a session named `name` that the client does not attach to.
fn new_detached(name: &str) -> ClientMessage {
    ClientMessage::NewSession(NewSession {
        name: Some(name.into()),
        ..NewSession::default()
    })
}

/// The answer to `new -d` for session `name`, with nothing to print.
fn created(name: &str) -> ServerMessage {
    ServerMessage::SessionCreated {
        name: name.into(),
        output: String::new(),
    }
}

/// The words of a command line.
pub(super) fn args(line: &[&str]) -> Vec<String> {
    line.iter().map(|word| (*word).to_owned()).collect()
}

/// A command line from a command-line client, aimed at `pane`.
pub(super) fn command(line: &[&str], pane: Option<u32>) -> ClientMessage {
    ClientMessage::Command {
        args: args(line),
        pane,
    }
}

/// The error of the next message, which must be a `CommandResult`.
pub(super) async fn result(rx: &mut OutboxReceiver) -> Option<String> {
    match recv(rx).await {
        ServerMessage::CommandResult { error, .. } => error,
        other => panic!("expected a command result, got {other:?}"),
    }
}

/// Asserts that client 1 still attaches to session `w` and that no pane
/// was started besides `w`'s first: the requests before it changed nothing.
async fn attaches_to_the_one_pane(rig: &Rig, rx: &mut OutboxReceiver) {
    rig.request(1, attach_session("w", SIZE)).await;
    let name = "w".to_owned();
    assert_eq!(recv(rx).await, ServerMessage::Attached { name });
    rig.settle().await;
    assert_eq!(rig.spawned.lock().unwrap().len(), 1);
}

/// Asserts that output from pane 0 reaches `rx`, a client attached to
/// session `w`, as a diff of its last frame.
async fn shows_output(rig: &Rig, rx: &mut OutboxReceiver) {
    rig.output(b"hi").await;
    let update = frame(rx).await;
    assert!(!update.full);
    assert!(update.runs.iter().any(|r| text(r).contains("hi")));
}

/// Whether `update` draws `ch` at `row`, `col`.
pub(super) fn draws(update: &FrameUpdate, row: u16, col: u16, ch: char) -> bool {
    keys::cell_at(update, row, col).is_some_and(|cell| cell.ch == ch)
}

/// Waits for a frame of `viewer`'s that draws the border of a left/right
/// split of the whole window.
async fn border_drawn(viewer: &mut OutboxReceiver) {
    while !draws(&frame(viewer).await, 0, 10, '│') {}
}

fn attach_session(target: &str, size: Size) -> ClientMessage {
    ClientMessage::AttachSession {
        target: Some(target.into()),
        terminal: terminal(size),
        environment: ClientEnvironment::default(),
    }
}

/// A client's terminal of `size`, whose erase character is DEL.
fn terminal(size: Size) -> HostTerminal {
    HostTerminal {
        size,
        erase: flummux_pty::ERASE,
    }
}

async fn recv(rx: &mut OutboxReceiver) -> ServerMessage {
    let msg = timeout(GUARD, rx.recv()).await.expect("message in time");
    msg.expect("outbox open")
}

/// What the server tells a client's terminal to report.
fn host_modes(mouse: MouseReport) -> ServerMessage {
    ServerMessage::HostModes {
        mouse,
        focus_events: false,
    }
}

/// What a person's terminal is told when the first agent connects.
fn focus_asked() -> ServerMessage {
    ServerMessage::HostModes {
        mouse: MouseReport::Off,
        focus_events: true,
    }
}

async fn frame(rx: &mut OutboxReceiver) -> FrameUpdate {
    match recv(rx).await {
        ServerMessage::Frame(update) => update,
        other => panic!("expected a frame, got {other:?}"),
    }
}

/// The next bytes written to a pane.
async fn next_write(pane: &mut FakePane) -> Vec<u8> {
    let write = timeout(GUARD, pane.next_write()).await;
    write.expect("write in time").expect("pane queue open")
}

fn text(run: &CellRun) -> String {
    run.cells.iter().map(|c| c.ch).collect()
}

/// Fifty lines of pane output, each its own message, ending on `49`.
fn numbered_lines() -> impl Iterator<Item = StateMsg> {
    (0..50).map(|i| {
        let bytes = format!("\r\n{i}").into_bytes();
        let next = NextRead::new().0;
        StateMsg::Pane(PaneEvent::Output {
            pane: PANE,
            bytes,
            next,
        })
    })
}

#[tokio::test]
async fn queued_pane_output_renders_once() {
    let (tx, mut rx) = outbox::recording(OUTBOX);
    let client = ClientId(1);
    let msg = new_session(true);
    let queued = [
        connected(client, tx),
        StateMsg::ClientRequest { client, msg },
    ];
    let rig = Rig::start_with(queued.into_iter().chain(numbered_lines()).collect());
    let update = first_frame(&mut rx).await;
    let shown: String = update.runs.iter().map(text).collect();
    assert!(shown.contains("49"), "the last line is shown: {shown:?}");
    rig.settle().await;
    assert!(rx.try_recv().is_err(), "one frame for the whole queue");
}

/// An outlet whose inbox is `tx`. Its status runs stop at once: the tests
/// that use it start none.
fn outlet_to(tx: &mpsc::Sender<StateMsg>) -> Outlet {
    Outlet {
        inbox: tx.downgrade(),
        runs: crate::job::runs().1,
    }
}

/// An inbox already holding `queued`, and the state's outlet to it.
fn queued_inbox(queued: impl Iterator<Item = StateMsg>) -> (mpsc::Receiver<StateMsg>, Outlet) {
    let (tx, rx) = mpsc::channel(INBOX);
    for msg in queued {
        tx.try_send(msg).expect("inbox has room");
    }
    (rx, outlet_to(&tx))
}

#[test]
fn drain_stops_when_a_frame_is_due() {
    let (mut state, _spawned, _receivers, clock) = fake_state(test_config(), INPUT_BACKLOG);
    let started = clock.now();
    clock.advance(Duration::from_millis(16));
    let (mut rx, inbox) = queued_inbox(numbered_lines().skip(1));
    let flow = drain_queued(&mut state, &mut rx, &inbox, started);
    assert_eq!(flow, Flow::Continue);
    assert_eq!(rx.len(), 49, "every message waits for the next batch");
}

#[test]
fn a_removal_inside_a_batch_is_not_lost() {
    let (mut state, _spawned, _receivers, clock) = fake_state(test_config(), INPUT_BACKLOG);
    let (tx, _outbox) = outbox::recording(OUTBOX);
    let client = ClientId(1);
    state.handle(connected(client, tx));
    let started = clock.now();
    let gone = StateMsg::ClientGone { client };
    let (mut rx, inbox) = queued_inbox(std::iter::once(gone).chain(numbered_lines()));
    let flow = drain_queued(&mut state, &mut rx, &inbox, started);
    assert_eq!(flow, Flow::Removed);
    assert!(state.is_empty());
    assert!(rx.is_empty(), "the whole queue was handled");
}

#[test]
fn a_stop_ends_the_batch_at_once() {
    let (mut state, _spawned, _receivers, clock) = fake_state(test_config(), INPUT_BACKLOG);
    let started = clock.now();
    let queued = [StateMsg::Shutdown, StateMsg::ConnectionEnded];
    let (mut rx, inbox) = queued_inbox(queued.into_iter());
    let flow = drain_queued(&mut state, &mut rx, &inbox, started);
    assert_eq!(flow, Flow::Stop);
    assert_eq!(rx.len(), 1, "nothing after the stop is handled");
}

#[tokio::test]
async fn an_idle_keystroke_renders_at_once() {
    let rig = Rig::start();
    let mut rx = rig.create(1).await;
    rig.input(1, b"\x02c").await;
    frame(&mut rx).await;
    rig.settle().await;
    assert!(rx.try_recv().is_err(), "one frame for one keystroke");
}

#[tokio::test]
async fn a_passed_deadline_comes_before_queued_messages() {
    let (mut rx, _inbox) = queued_inbox(numbered_lines());
    let msg = next_message(Some(Duration::ZERO), true, &mut rx).await;
    assert!(matches!(msg, Some(StateMsg::Deadline)), "{msg:?}");
    assert_eq!(rx.len(), 50);
}

#[tokio::test]
async fn a_waiting_turn_comes_after_queued_messages() {
    let (tx, mut rx) = mpsc::channel(INBOX);
    tx.try_send(StateMsg::ConnectionEnded)
        .expect("inbox has room");
    let msg = next_message(None, true, &mut rx).await;
    assert!(matches!(msg, Some(StateMsg::ConnectionEnded)), "{msg:?}");
    let msg = next_message(None, true, &mut rx).await;
    assert!(matches!(msg, Some(StateMsg::Turn)), "{msg:?}");
    drop(tx);
    assert!(next_message(None, true, &mut rx).await.is_none());
}

/// A cursor position report for row 1, column `col`.
fn cpr(col: usize) -> Vec<u8> {
    format!("\x1b[1;{col}R").into_bytes()
}

/// What [`keystroke_after_reads`] saw.
struct Keystroke {
    /// What was written to the pane, in order.
    writes: Vec<Vec<u8>>,
    /// Where in `writes` the keystroke is.
    k: usize,
    /// One receiver per read, in order; each closes when its read is fed.
    fed: Vec<oneshot::Receiver<()>>,
    _rig: Rig,
    _outbox: OutboxReceiver,
}

/// Queues a session, one `Input` per entry of `splits`, then each of `reads`
/// and a keystroke `k`, feeds one cell per turn, and collects `count` writes
/// to `into`.
async fn keystroke_after_reads(
    splits: &[&[u8]],
    reads: Vec<(PaneId, Vec<u8>)>,
    into: PaneId,
    count: usize,
) -> Keystroke {
    let (tx, outbox) = outbox::recording(OUTBOX);
    let client = ClientId(1);
    let input = |bytes: &[u8]| StateMsg::ClientRequest {
        client,
        msg: ClientMessage::Input(bytes.to_vec()),
    };
    let mut queued = vec![
        connected(client, tx),
        StateMsg::ClientRequest {
            client,
            msg: new_session(true),
        },
    ];
    queued.extend(splits.iter().map(|bytes| input(bytes)));
    let mut fed = Vec::new();
    for (pane, bytes) in reads {
        let (next, closed) = NextRead::new();
        fed.push(closed);
        queued.push(StateMsg::Pane(PaneEvent::Output { pane, bytes, next }));
    }
    queued.push(input(b"k"));
    let rig = Rig::start_budgeted(queued, 1);
    let mut pane = rig.pane(into).await;
    let mut writes = Vec::new();
    while writes.len() < count {
        writes.push(next_write(&mut pane).await);
    }
    let k = writes
        .iter()
        .position(|w| w == b"k")
        .expect("the keystroke came");
    Keystroke {
        writes,
        k,
        fed,
        _rig: rig,
        _outbox: outbox,
    }
}

/// Asserts that `fed` closes: the read was fed in full and its reader may
/// read again.
async fn assert_fed(fed: &mut oneshot::Receiver<()>) {
    let closed = timeout(GUARD, fed).await.expect("fed in time");
    assert!(closed.is_err(), "the reader may read again");
}

#[tokio::test]
async fn a_keystroke_queued_after_a_read_is_handled_before_the_read_is_fed() {
    let reads = vec![(PANE, b"x\x1b[6n".repeat(4))];
    let mut seen = keystroke_after_reads(&[], reads, PANE, 5).await;
    let reports: Vec<Vec<u8>> = seen.writes.iter().filter(|w| *w != b"k").cloned().collect();
    assert_eq!(reports, (2..6).map(cpr).collect::<Vec<_>>(), "in order");
    let (k, writes) = (seen.k, &seen.writes);
    assert!(0 < k && k < 4, "the keystroke came at {k} of {writes:?}");
    assert_fed(&mut seen.fed[0]).await;
}

#[tokio::test]
async fn a_keystroke_behind_reads_from_two_panes_waits_one_turn_of_its_own() {
    let read = b"\x1b[6nx".repeat(4);
    let reads = vec![(PaneId(0), read.clone()), (PaneId(1), read)];
    let mut seen = keystroke_after_reads(&[b"\x02%"], reads, PaneId(1), 5).await;
    let reports: Vec<Vec<u8>> = seen.writes.iter().filter(|w| *w != b"k").cloned().collect();
    assert_eq!(reports, (1..5).map(cpr).collect::<Vec<_>>(), "in order");
    let (k, writes) = (seen.k, &seen.writes);
    assert!(
        k <= 1,
        "the keystroke came at {k} of {writes:?}, after more than one turn of its pane's read"
    );
    for fed in &mut seen.fed {
        assert_fed(fed).await;
    }
}

#[test]
fn a_batch_of_turns_stops_when_a_frame_is_due() {
    let (state, _spawned, _receivers, clock) = fake_state(test_config(), INPUT_BACKLOG);
    let mut state = state.with_limits(Limits {
        feed_budget: 1,
        ..Limits::default()
    });
    let (tx, _outbox) = outbox::recording(OUTBOX);
    let client = ClientId(1);
    state.handle(connected(client, tx));
    state.handle(StateMsg::ClientRequest {
        client,
        msg: new_session(true),
    });
    let next = NextRead::new().0;
    state.pane_read(PANE, b"x\x1b[2b\x1b[3b".to_vec(), next);
    assert!(state.has_backlog());
    let started = clock.now();
    clock.advance(Duration::from_millis(16));
    let (mut rx, inbox) = queued_inbox(std::iter::empty());
    let flow = drain_queued(&mut state, &mut rx, &inbox, started);
    assert_eq!(flow, Flow::Continue);
    assert!(state.has_backlog(), "the rest waits for the next batch");
}

mod activity;
mod agent;
mod agent_actions;
mod agent_activity;
mod agent_buffers;
mod agent_input;
mod agent_read;
mod buffers;
mod cli;
mod cli_clients;
mod clients;
mod command_line_access;
mod confirm;
mod floating;
mod keys;
mod kill;
mod lifecycle;
mod message;
mod naming;
mod new_session;
mod new_window;
mod options;
mod pane_targets;
mod paste;
mod pending;
mod pulse;
mod question;
mod reload;
mod respawn_check;
mod scripting;
mod session;
mod spawn;
mod sync;
mod wait;
mod wire;
