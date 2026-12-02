use std::time::Duration;

use flummux_protocol::{CellRun, DetachReason, FrameUpdate};
use tokio::task::JoinHandle;
use tokio::time::timeout;

use super::*;
use crate::model::PaneId;
use crate::policy::Policy;
use crate::pty::PaneRequest;
use crate::render::PULSE_TICKS;
use crate::testing::{Receivers, Spawned, fake_state};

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
    /// What the state last reported about pulsing highlights.
    animating: watch::Receiver<bool>,
    /// How many ticks the ticker has passed to the state.
    ticks: Arc<AtomicUsize>,
}

impl Rig {
    fn start() -> Rig {
        Rig::start_with(Vec::new())
    }

    /// Starts with `queued` already in the inbox, so the state task finds
    /// them in this order whatever the scheduling.
    fn start_with(queued: Vec<StateMsg>) -> Rig {
        let (state, spawned, receivers) = fake_state(Policy::safe(), 16);
        let (tx, rx) = mpsc::channel(INBOX);
        for msg in queued {
            tx.try_send(msg).expect("inbox has room");
        }
        let pending = Pending::default();
        let (flag, animating) = watch::channel(false);
        let ticks = spawn_counted_ticker(tx.clone(), animating.clone());
        let task = tokio::spawn(run_state(state, rx, pending.clone(), flag));
        Rig {
            tx,
            task,
            pending,
            spawned,
            receivers,
            animating,
            ticks,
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

    /// Connects client 1 to a new session and takes the first pane's
    /// request queue.
    async fn create_with_pane(
        &self,
    ) -> (mpsc::Receiver<ServerMessage>, mpsc::Receiver<PaneRequest>) {
        let rx = self.create(1).await;
        (rx, self.pane(PANE))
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
    // The pane starts at the client's size, not `UNATTACHED_SIZE`.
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
    let (_rx, mut pane) = rig.create_with_pane().await;
    rig.output(b"\x1b[6n").await;
    assert_eq!(next_write(&mut pane).await, b"\x1b[1;1R");
}

/// Sends `input` as client 1 and checks the client is detached by request.
async fn assert_input_detaches(rig: &Rig, rx: &mut mpsc::Receiver<ServerMessage>, input: &[u8]) {
    rig.request(1, ClientMessage::Input(input.to_vec())).await;
    let reason = DetachReason::Requested;
    assert_eq!(recv(rx).await, ServerMessage::Detached { reason });
}

#[tokio::test]
async fn prefix_d_from_client_detaches_it() {
    let rig = Rig::start();
    let mut rx = rig.create(1).await;
    assert_input_detaches(&rig, &mut rx, b"\x02d").await;
}

/// Whether `update` draws `ch` at `row`, `col`.
fn draws(update: &FrameUpdate, row: u16, col: u16, ch: char) -> bool {
    update.runs.iter().any(|run| {
        let cell = col
            .checked_sub(run.col)
            .and_then(|first| run.cells.get(usize::from(first)));
        run.row == row && cell.is_some_and(|c| c.ch == ch)
    })
}

/// Asserts that nothing has been written to `pane` so far.
fn assert_no_write(pane: &mut mpsc::Receiver<PaneRequest>) {
    while let Ok(request) = pane.try_recv() {
        assert!(matches!(request, PaneRequest::Resize(_)), "{request:?}");
    }
}

#[tokio::test]
async fn prefix_percent_splits_the_active_pane() {
    let rig = Rig::start();
    let (mut rx, mut first) = rig.create_with_pane().await;
    rig.input(1, b"\x02%").await;
    loop {
        let update = frame(&mut rx).await;
        if draws(&update, 0, 10, '│') {
            break;
        }
    }
    let spawned = rig.spawned.lock().unwrap().clone();
    assert_eq!(spawned.len(), 2);
    assert_eq!(spawned[1].0, PaneId(1));
    assert_eq!(spawned[1].2, Size { cols: 9, rows: 5 });
    assert_no_write(&mut first);
}

#[tokio::test]
async fn prefix_c_opens_a_window_that_receives_typing() {
    let rig = Rig::start();
    let (mut rx, mut first) = rig.create_with_pane().await;
    rig.output(b"old").await;
    rig.input(1, b"\x02cnew").await;
    rig.settle().await;
    let spawned = rig.spawned.lock().unwrap().clone();
    assert_eq!(spawned.len(), 2);
    assert_eq!(spawned[1].0, PaneId(1));
    assert_eq!(spawned[1].2, SIZE);
    let mut second = rig.pane(PaneId(1));
    assert_eq!(next_write(&mut second).await, b"new");
    assert_no_write(&mut first);
    let mut shown = String::new();
    while let Ok(ServerMessage::Frame(update)) = rx.try_recv() {
        shown = update.runs.iter().map(text).collect();
    }
    assert_ne!(shown, "", "a frame was sent");
    assert!(!shown.contains("old"), "the new window is shown: {shown:?}");
}

#[tokio::test]
async fn unbound_prefix_key_is_swallowed() {
    let rig = Rig::start();
    let (_rx, mut pane) = rig.create_with_pane().await;
    rig.input(1, b"\x02x").await;
    rig.input(1, b"y").await;
    assert_eq!(next_write(&mut pane).await, b"y");
}

#[tokio::test]
async fn typing_goes_to_the_newly_focused_pane() {
    let rig = Rig::start();
    let (_rx, mut first) = rig.create_with_pane().await;
    rig.input(1, b"\x02%ab").await;
    rig.settle().await;
    let mut second = rig.pane(PaneId(1));
    assert_eq!(next_write(&mut second).await, b"ab");
    assert_no_write(&mut first);
    rig.input(1, b"\x02;c").await;
    assert_eq!(next_write(&mut first).await, b"c");
    assert_no_write(&mut second);
}

#[tokio::test]
async fn detach_works_when_the_pane_queue_is_full() {
    let rig = Rig::start();
    let mut rx = rig.create(1).await;
    // The fake pane's queue holds 16 requests and nothing drains it.
    for _ in 0..16 {
        rig.request(1, ClientMessage::Input(b"x".to_vec())).await;
    }
    assert_input_detaches(&rig, &mut rx, b"x\x02d").await;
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
async fn absurd_wire_sizes_are_bounded_and_the_loop_survives() {
    let rig = Rig::start();
    let huge = Size {
        cols: u16::MAX,
        rows: u16::MAX,
    };
    let cap = Size::new(u16::MAX, u16::MAX);
    let join = ClientMessage::NewSession {
        name: Some("w".into()),
        command: None,
        cwd: None,
        size: huge,
        attach: true,
    };
    let (mut rx, first) = rig.join(1, join).await;
    assert_eq!(first.size, cap);
    assert_eq!(rig.spawned.lock().unwrap()[0].2, cap);
    rig.request(1, ClientMessage::Resize(huge)).await;
    let _b = rig.join(2, attach_session("w", huge)).await;
    rig.output(b"ok").await;
    let update = frame(&mut rx).await;
    assert_eq!(update.size, cap);
    assert!(update.runs.len() <= usize::from(cap.rows));
}

#[tokio::test]
async fn dropped_last_frame_is_redrawn_once_the_outbox_drains() {
    let rig = Rig::start();
    let mut rx = rig.connect(1, 2).await;
    rig.request(1, new_session(true)).await;
    // The outbox holds two messages; the third (a frame) is dropped.
    rig.output(b"a").await;
    rig.output(b"b").await;
    rig.settle().await;
    let backlog: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    assert_eq!(backlog.len(), 2);
    // The pane is quiet from here on, as after the end of a burst.
    rig.send(StateMsg::OutboxDrained {
        client: ClientId(1),
    })
    .await;
    let redraw = frame(&mut rx).await;
    assert!(redraw.full);
    assert!(redraw.runs.iter().any(|r| text(r).contains("ab")));
}

/// Client 1 at [`SIZE`] attached to `w`, then client 2 attached to it at a
/// smaller size, which shrinks the session.
async fn rig_with_smaller_second_client() -> (
    Rig,
    mpsc::Receiver<ServerMessage>,
    mpsc::Receiver<ServerMessage>,
) {
    let rig = Rig::start();
    let a = rig.create(1).await;
    let (b, _) = rig.join(2, attach_session("w", Size::new(10, 3))).await;
    (rig, a, b)
}

#[tokio::test]
async fn clients_resized_by_a_reaped_client_are_redrawn_without_another_event() {
    let (rig, mut a, b) = rig_with_smaller_second_client().await;
    assert!(
        frame(&mut a).await.full,
        "the shrink to B's size is redrawn"
    );
    rig.output(b"x").await;
    assert!(!frame(&mut a).await.full);
    // B vanishes without a word; rendering finds its outbox closed and
    // removes it, which grows the session back to A's size.
    drop(b);
    rig.output(b"y").await;
    assert!(!frame(&mut a).await.full);
    assert!(frame(&mut a).await.full, "the regrown layout is redrawn");
}

#[tokio::test]
async fn stalled_client_gets_full_redraw_and_does_not_block_others() {
    let rig = Rig::start();
    let mut a = rig.create(1).await;
    let (mut b, _) = rig.join(2, attach_session("w", SIZE)).await;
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
    let (rig, mut a, _b) = rig_with_smaller_second_client().await;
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

/// Client `n` connects, and a request it makes is answered: only a
/// running state task can do that.
async fn assert_running(rig: &Rig, n: u64) {
    let mut rx = rig.connect(n, OUTBOX).await;
    rig.request(n, attach_session("nope", SIZE)).await;
    assert!(matches!(recv(&mut rx).await, ServerMessage::Error { .. }));
}

#[tokio::test]
async fn pending_connection_keeps_an_emptied_server_alive() {
    let rig = Rig::start();
    let guard = rig.pending.enter(&rig.tx);
    let _rx = rig.create(1).await;
    rig.send(StateMsg::Pane(PaneEvent::Exited { pane: PANE }))
        .await;
    rig.send(StateMsg::ClientGone {
        client: ClientId(1),
    })
    .await;
    // The state is empty now, but a connection may yet register.
    rig.settle().await;
    assert_running(&rig, 2).await;
    rig.send(StateMsg::ClientGone {
        client: ClientId(2),
    })
    .await;
    rig.settle().await;
    assert_running(&rig, 3).await;
    rig.send(StateMsg::ClientGone {
        client: ClientId(3),
    })
    .await;
    rig.settle().await;
    // The connection ends without registering: its wake-up lets the
    // server act on the removal it was holding back on.
    drop(guard);
    rig.ends().await;
}

#[tokio::test]
async fn registration_queued_behind_the_last_removal_keeps_the_server_alive() {
    let (tx, rx) = mpsc::channel(OUTBOX);
    let gone = ClientId(1);
    let rig = Rig::start_with(vec![
        StateMsg::ClientConnected {
            client: gone,
            tx: mpsc::channel(OUTBOX).0,
        },
        StateMsg::ClientGone { client: gone },
        StateMsg::ClientConnected {
            client: ClientId(2),
            tx,
        },
    ]);
    let mut rx = rx;
    rig.request(2, new_session(false)).await;
    let name = "w".to_owned();
    assert_eq!(recv(&mut rx).await, ServerMessage::SessionCreated { name });
}

/// Asserts nothing reaches a client for a long stretch of virtual time.
/// With time paused the clock jumps ahead whenever every task is idle,
/// so this ends early only if a timer (the ticker's) makes the state
/// send something.
async fn assert_quiet(rx: &mut mpsc::Receiver<ServerMessage>, why: &str) {
    let quiet = timeout(Duration::from_secs(60), rx.recv()).await;
    assert!(quiet.is_err(), "{why}: got {quiet:?}");
}

#[tokio::test(start_paused = true)]
async fn ticker_runs_only_while_animating() {
    let mut rig = Rig::start();
    let mut rx = rig.create(1).await;
    assert_quiet(&mut rx, "no frames before anything is highlighted").await;
    assert_eq!(rig.ticks.load(Ordering::SeqCst), 0);
    assert!(!rig.animating.has_changed().unwrap());

    rig.send(StateMsg::Highlight {
        pane: PANE,
        on: true,
    })
    .await;
    frame(&mut rx).await;
    assert!(rig.animating.has_changed().unwrap());
    assert!(*rig.animating.borrow_and_update());
    rig.output(b"x").await;
    frame(&mut rx).await;
    assert!(
        !rig.animating.has_changed().unwrap(),
        "the flag is only sent when it changes"
    );
    let start = Instant::now();
    for _ in 0..PULSE_TICKS {
        frame(&mut rx).await;
    }
    assert_eq!(start.elapsed(), TICK * u32::try_from(PULSE_TICKS).unwrap());
    assert_quiet(&mut rx, "a steady highlight is not redrawn").await;
    let ticks = rig.ticks.load(Ordering::SeqCst);
    assert_eq!(
        ticks,
        usize::try_from(PULSE_TICKS).unwrap(),
        "no ticks after the pulse"
    );
    assert!(!*rig.animating.borrow_and_update());
}
