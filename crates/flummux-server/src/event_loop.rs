//! The state actor: one task owns the [`State`] and handles every client
//! request and pane event in turn, so the state needs no locks.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use flummux_protocol::{ClientMessage, ServerMessage, Size};
use tokio::sync::mpsc::{
    self,
    error::{TryRecvError, TrySendError},
};
use tokio::sync::watch;
use tokio::task::JoinError;
use tokio::time::{Instant, MissedTickBehavior};

use crate::bindings::{Binding, command_for, send_keys_command};
use crate::clock::SystemClock;
use crate::command::{Actor, Command, CommandError, Outcome, Requester};
use crate::keys::InputAction;
use crate::model::{ClientId, Focus, PaneId};
use crate::outbox::OutboxSender;
use crate::pty::{PaneEvent, ProcessProbe, PtySpawner, SpawnError};
use crate::settings::{LoadError, ServerConfig, load_server_config};
use crate::state::{Effect, ReloadEnv, StartReply, State};

/// How many messages may queue for the state task. Pane output takes at most
/// one slot per pane, because a pane's reader has one read in flight (see
/// `read_task`), so a flood fills the inbox only when more than `INBOX` panes
/// print at once: a keystroke waits behind at most one read per pane with
/// output.
pub(crate) const INBOX: usize = 1024;
/// How many messages other than frames may queue for one client before more
/// are refused; a client's frames take one slot (see `outbox`).
pub(crate) const OUTBOX: usize = 64;
/// How many pane events may queue before pane readers wait. The same gate
/// holds here: the forwarder holds at most one `Output` per pane (and its
/// `Exited`), so it waits only when the inbox is full.
const PANE_EVENTS: usize = 64;
/// The size a client is registered with until it attaches with its real one.
const UNATTACHED_SIZE: Size = Size { cols: 80, rows: 24 };
/// How often the state is sent a [`StateMsg::Tick`] while something pulses.
const TICK: Duration = Duration::from_millis(100);

/// Something for the state task to handle.
#[derive(Debug)]
pub(crate) enum StateMsg {
    /// A client finished its handshake. Sent only after a successful one.
    ClientConnected {
        /// The client's id.
        client: ClientId,
        /// Its outbox, of capacity [`OUTBOX`].
        tx: OutboxSender,
    },
    /// A client sent a request.
    ClientRequest {
        /// Who sent it.
        client: ClientId,
        /// What it says.
        msg: ClientMessage,
    },
    /// A client's connection emptied an outbox that had refused a message.
    /// Only a wake-up: `HostModes` refused then is owed to the client, and
    /// without this nothing would offer it again until the next event.
    OutboxDrained {
        /// Whose outbox emptied.
        client: ClientId,
    },
    /// A client's connection ended.
    ClientGone {
        /// Who left.
        client: ClientId,
    },
    /// A pane printed something or exited. Its output is fed in turns, so a
    /// read that leaves a backlog is not all fed when this is handled.
    Pane(PaneEvent),
    /// A connection that was counted as pending ended. Only a wake-up: it
    /// lets a server that was waiting on that connection re-check whether it
    /// may exit.
    ConnectionEnded,
    /// Time passed: advances highlight pulses. Sent only while the state
    /// reports that something pulses.
    Tick,
    /// The state's next deadline came. Made by [`run_state`] itself (in
    /// [`next_message`], or in [`drain_queued`] when a timer falls due
    /// within a batch), and sent by tests that move their clock.
    Deadline,
    /// A pane with a backlog is due a turn. Made by [`run_state`] itself
    /// when its inbox is empty; never sent.
    Turn,
    /// Highlights a pane or clears its highlight. Nothing in the server
    /// sets highlights yet, so only tests send this.
    #[cfg(test)]
    Highlight {
        /// The pane.
        pane: PaneId,
        /// Whether to highlight it or clear its highlight.
        on: bool,
    },
    /// A configuration file was read and resolved, or could not be.
    ConfigLoaded {
        /// The request it answers.
        seq: u64,
        /// The configuration, or why there is none.
        result: Box<Result<ServerConfig, LoadError>>,
    },
    /// A pane's process started, or could not be.
    PaneStarted {
        /// The pane it is for.
        pane: PaneId,
        /// What names its foreground process, or why it did not start.
        result: Result<Box<dyn ProcessProbe>, SpawnError>,
    },
    /// The server is stopping.
    Shutdown,
}

/// How many connections are accepted but not yet known to the state.
///
/// A connection that is still handshaking, or whose `ClientConnected` is
/// still in the inbox, cannot keep the server alive by being in the state, so
/// it is counted here instead.
#[derive(Debug, Clone, Default)]
pub(crate) struct Pending(Arc<AtomicUsize>);

impl Pending {
    /// Counts a new connection until the returned guard is dropped. Take it
    /// before the connection's task starts, so there is no moment in which the
    /// connection is accepted but uncounted.
    pub(crate) fn enter(&self, inbox: &mpsc::Sender<StateMsg>) -> PendingGuard {
        self.0.fetch_add(1, Ordering::SeqCst);
        PendingGuard {
            count: Arc::clone(&self.0),
            inbox: inbox.clone(),
        }
    }

    /// How many connections are pending now.
    fn count(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }
}

/// One pending connection. Drop it only once its `ClientConnected` has been
/// sent (or the connection is over): then a count of zero guarantees every
/// registration is already in the inbox.
#[derive(Debug)]
pub(crate) struct PendingGuard {
    count: Arc<AtomicUsize>,
    inbox: mpsc::Sender<StateMsg>,
}

impl Drop for PendingGuard {
    fn drop(&mut self) {
        self.count.fetch_sub(1, Ordering::SeqCst);
        // Wakes a loop that was waiting on this connection. `try_send`, so a
        // dropping task never waits: if the inbox is full the loop has
        // messages to handle and re-checks after each, and if it is closed
        // there is nobody to wake.
        if self.inbox.try_send(StateMsg::ConnectionEnded).is_err() {
            tracing::trace!("no wake-up sent for an ended connection");
        }
    }
}

/// What the loop does after handling a message. Ordered by precedence: a
/// batch of messages flows as the greatest of its messages' flows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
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
/// Even then it waits for connections that are still [`Pending`], and for
/// registrations already in the inbox, since those clients are about to
/// appear in the state.
///
/// `inbox` is where the results of [`Effect`]s are posted. It is weak, so
/// work still running off the state task (a load, a pane's start) cannot
/// keep the loop's own channel open.
///
/// Messages are handled in batches: the first one that arrives, then those
/// already queued behind it, until a frame is due or a deadline is (see
/// [`drain_queued`]). Clients get one frame per batch. A batch that begins
/// with [`StateMsg::Deadline`] is that message alone, so what it does (a
/// released update, an expired Escape or message) is drawn at once.
///
/// Pane output is fed in turns of bounded work, and panes with backlogs
/// take turns in the order their reads came. Within a batch, turns and
/// messages alternate, so a keystroke, a command or another pane's output
/// waits for one turn for each message ahead of it in the batch, besides the
/// turn each newly arrived read ahead of it takes as it is handled. While a backlog is left, the loop yields to the runtime
/// between batches and then goes on at once: with the next message if there
/// is one, else with a [`StateMsg::Turn`].
///
/// After each batch `animating` is set to whether the state needs ticks, for
/// [`tick_while_animating`]; receivers are woken only when that changes.
pub(crate) async fn run_state(
    mut state: State,
    mut rx: mpsc::Receiver<StateMsg>,
    pending: Pending,
    animating: watch::Sender<bool>,
    inbox: mpsc::WeakSender<StateMsg>,
) {
    // Remembered across wake-ups: a removal emptied the state, and the server
    // is waiting for pending connections to decide whether to exit.
    let mut candidate = false;
    while let Some(msg) = next_message(state.until_deadline(), state.has_backlog(), &mut rx).await {
        let started = state.now();
        let deadline = matches!(msg, StateMsg::Deadline);
        let mut flow = match msg {
            // `drain_queued` takes this turn, so that a message comes next.
            StateMsg::Turn => Flow::Continue,
            msg => handle_one(&mut state, msg, &inbox),
        };
        if flow != Flow::Stop && !deadline {
            flow = flow.max(drain_queued(&mut state, &mut rx, &inbox, started));
        }
        if render(&mut state, flow, &mut candidate) == Flow::Stop {
            return;
        }
        if candidate && may_exit(&mut state, &mut rx, &pending, &mut candidate, &inbox) {
            return;
        }
        let now = state.is_animating();
        animating.send_if_modified(|was| std::mem::replace(was, now) != now);
    }
}

/// The next message for the state: the first one in the inbox, or
/// [`StateMsg::Deadline`] once `until_deadline` has passed. When
/// `turn_waiting`, it does not wait: an empty inbox gives
/// [`StateMsg::Turn`]. `None` when the inbox is closed and empty.
///
/// A deadline that has already passed comes first, so a flood of messages
/// or turns cannot hold it back; the messages wait for the render of that
/// deadline alone.
async fn next_message(
    until_deadline: Option<Duration>,
    turn_waiting: bool,
    rx: &mut mpsc::Receiver<StateMsg>,
) -> Option<StateMsg> {
    // A deadline or a turn can stay due across passes, so these yield
    // first: without an await, returning at once would starve the other
    // tasks on this thread.
    if until_deadline.is_some_and(|wait| wait.is_zero()) {
        tokio::task::yield_now().await;
        return Some(StateMsg::Deadline);
    }
    if turn_waiting {
        tokio::task::yield_now().await;
        return match rx.try_recv() {
            Ok(msg) => Some(msg),
            Err(TryRecvError::Empty) => Some(StateMsg::Turn),
            Err(TryRecvError::Disconnected) => None,
        };
    }
    let Some(wait) = until_deadline else {
        return rx.recv().await;
    };
    tokio::select! {
        msg = rx.recv() => msg,
        () = tokio::time::sleep(wait) => Some(StateMsg::Deadline),
    }
}

/// Sends `inbox` a [`StateMsg::Tick`] every [`TICK`] while `animating` is
/// true, and nothing at all while it is false. Returns once the inbox or
/// `animating` closes.
///
/// Ticks are offered with `try_send`: a tick that finds the inbox full is
/// dropped, which only slows the pulse, while waiting could hold up the
/// messages that do need handling.
pub(crate) async fn tick_while_animating(
    inbox: mpsc::Sender<StateMsg>,
    mut animating: watch::Receiver<bool>,
) {
    loop {
        tokio::select! {
            on = animating.wait_for(|on| *on) => if on.is_err() { return },
            () = inbox.closed() => return,
        }
        let mut ticks = tokio::time::interval_at(Instant::now() + TICK, TICK);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = ticks.tick() => {}
                changed = animating.changed() => match changed {
                    Ok(()) if *animating.borrow_and_update() => continue,
                    Ok(()) => break,
                    Err(_) => return,
                },
            }
            if let Err(TrySendError::Closed(_)) = inbox.try_send(StateMsg::Tick) {
                return;
            }
        }
    }
}

/// Handles one message, starts the work it queued, and renders. Sets
/// `candidate` if it emptied the state.
fn apply(
    state: &mut State,
    msg: StateMsg,
    candidate: &mut bool,
    inbox: &mpsc::WeakSender<StateMsg>,
) -> Flow {
    let flow = handle_one(state, msg, inbox);
    render(state, flow, candidate)
}

/// Handles one message and starts the work it queued, without rendering.
fn handle_one(state: &mut State, msg: StateMsg, inbox: &mpsc::WeakSender<StateMsg>) -> Flow {
    let flow = state.handle(msg);
    run_effects(state, inbox);
    flow
}

/// Takes turns of pane output and handles the messages already queued in
/// `rx`, without rendering, until neither is left, a message stops the
/// loop, a deadline is due, which is handled and ends the batch, or a frame
/// is due for changes that began at `started`. The deadline is checked
/// before each step, ahead of the frame gap, so a timer is acted on at most
/// one step late and drawn by the render that ends the batch. Turns and messages alternate, a turn first; when one
/// runs out the other goes on alone. Returns the batch's flow:
/// [`Flow::Stop`] if any message stopped, else [`Flow::Removed`] if any
/// removed, else [`Flow::Continue`]. Turns and messages left wait for the
/// next batch.
fn drain_queued(
    state: &mut State,
    rx: &mut mpsc::Receiver<StateMsg>,
    inbox: &mpsc::WeakSender<StateMsg>,
    started: std::time::Instant,
) -> Flow {
    let mut flow = Flow::Continue;
    while flow != Flow::Stop {
        // The deadline comes before the frame gap: when both are up, the
        // render that ends this batch must show the timer's effect.
        if state.deadline_due() {
            flow = flow.max(handle_one(state, StateMsg::Deadline, inbox));
            break;
        }
        if state.frame_due(started) {
            break;
        }
        let turned = state.has_backlog();
        if turned {
            state.take_turn();
        }
        match rx.try_recv() {
            Ok(msg) => flow = flow.max(handle_one(state, msg, inbox)),
            Err(_) if turned => {}
            Err(_) => break,
        }
    }
    flow
}

/// Sends the frames owed for a batch whose flow was `flow`, and returns
/// whether to stop. Sets `candidate` if the batch or the render emptied the
/// state.
fn render(state: &mut State, flow: Flow, candidate: &mut bool) -> Flow {
    // Rendering can find closed outboxes and remove those clients too.
    let dropped = state.render_dirty();
    if flow == Flow::Removed || dropped {
        *candidate = state.is_empty();
    }
    if flow == Flow::Stop {
        Flow::Stop
    } else {
        Flow::Continue
    }
}

/// Whether a server whose state was emptied may now exit. Clears `candidate`
/// if the state has filled again.
///
/// A pending connection counts as a client. At zero, everything that ever
/// registered is already in the inbox, so draining it settles the question.
fn may_exit(
    state: &mut State,
    rx: &mut mpsc::Receiver<StateMsg>,
    pending: &Pending,
    candidate: &mut bool,
    inbox: &mpsc::WeakSender<StateMsg>,
) -> bool {
    loop {
        if !state.is_empty() {
            *candidate = false;
            return false;
        }
        if pending.count() > 0 {
            return false;
        }
        let Ok(msg) = rx.try_recv() else {
            return true;
        };
        if apply(state, msg, candidate, inbox) == Flow::Stop {
            return true;
        }
    }
}

/// Starts the work the state queued. Nothing here waits: each load and each
/// pane's start runs on a blocking thread and posts its result to the inbox.
fn run_effects(state: &mut State, inbox: &mpsc::WeakSender<StateMsg>) {
    for effect in state.take_effects() {
        let Some(inbox) = inbox.upgrade() else {
            tracing::debug!("the server is stopping; queued work dropped");
            return;
        };
        match effect {
            Effect::LoadConfig { seq, source } => {
                let shell = state.shell_env();
                let load = move || load_server_config(&source, shell.as_deref());
                let report = move |loaded: Result<_, JoinError>| StateMsg::ConfigLoaded {
                    seq,
                    result: Box::new(loaded.map_err(LoadError::from).and_then(|result| result)),
                };
                tokio::spawn(off_the_state_task(load, report, inbox));
            }
            Effect::StartPane(start) => {
                let pane = start.pane;
                let spawner = state.spawner();
                let report = move |started: Result<_, JoinError>| StateMsg::PaneStarted {
                    pane,
                    result: started.map_err(SpawnError::Interrupted).and_then(|r| r),
                };
                tokio::spawn(off_the_state_task(
                    move || spawner.spawn(start),
                    report,
                    inbox,
                ));
            }
        }
    }
}

/// Does `work` on a blocking thread and posts what `report` makes of the
/// result to `inbox`, unless the server has stopped listening.
async fn off_the_state_task<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    report: impl FnOnce(Result<T, JoinError>) -> StateMsg,
    inbox: mpsc::Sender<StateMsg>,
) {
    let done = tokio::task::spawn_blocking(work).await;
    if inbox.send(report(done)).await.is_err() {
        tracing::debug!("the server stopped before work off the state task finished");
    }
}

/// A state whose panes run on real PTYs and report to `inbox`, for
/// [`run_state`] to consume.
///
/// The receiver of `teardowns` sees that channel close once the state is
/// dropped, no pane start is in flight and every pane's teardown has ended:
/// its process reaped, or a failure to reap it logged.
pub(crate) fn pty_state(
    config: ServerConfig,
    pane_env: Vec<(String, String)>,
    reload: ReloadEnv,
    inbox: &mpsc::Sender<StateMsg>,
    teardowns: mpsc::Sender<()>,
) -> State {
    let spawner = PtySpawner::new(forward_pane_events(inbox.clone()), teardowns);
    State::new(
        config,
        Arc::new(spawner),
        pane_env,
        Box::new(SystemClock),
        reload,
    )
}

/// A channel for pane events whose contents are passed on to the state in
/// order. It waits when the state's inbox is full. Each pane's reader also
/// waits until its last read is fed, so a pane printing faster than the
/// state can keep up is slowed down rather than buffered without bound. The
/// state never sends to panes on this path, so it cannot stall.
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

/// [`Flow::Removed`] when a session `ended`, else [`Flow::Continue`].
fn removed_if(ended: bool) -> Flow {
    if ended { Flow::Removed } else { Flow::Continue }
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
        Outcome::Detached
        | Outcome::Resized
        | Outcome::InputSent
        | Outcome::PaneCreated { .. }
        | Outcome::WindowCreated { .. }
        | Outcome::WindowSelected { .. }
        | Outcome::PaneSelected { .. }
        | Outcome::PaneResized
        | Outcome::ZoomToggled { .. }
        | Outcome::PaneKilled
        | Outcome::PaneBroken { .. }
        | Outcome::PaneScrolled
        | Outcome::MessageShown
        | Outcome::ReloadQueued => None,
    }
}

impl State {
    /// Handles one message. Nothing a client or pane sends can make this
    /// fail: problems are replied to or logged.
    fn handle(&mut self, msg: StateMsg) -> Flow {
        match msg {
            StateMsg::ClientConnected { client, tx } => {
                self.add_client(client, tx, UNATTACHED_SIZE);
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
            StateMsg::Pane(PaneEvent::Output { pane, bytes, next }) => {
                self.pane_read(pane, bytes, next);
                Flow::Continue
            }
            StateMsg::Pane(PaneEvent::Exited { pane }) => {
                removed_if(self.tracking_focus(|state| state.process_exited(pane)))
            }
            StateMsg::PaneStarted { pane, result } => {
                removed_if(self.tracking_focus(|state| state.pane_started(pane, result)))
            }
            StateMsg::OutboxDrained { client } => {
                // The render after every batch offers the owed host modes.
                tracing::trace!(%client, "outbox drained");
                Flow::Continue
            }
            StateMsg::ConnectionEnded => Flow::Continue,
            StateMsg::Tick => {
                self.tick();
                Flow::Continue
            }
            StateMsg::Deadline => {
                self.on_deadline();
                Flow::Continue
            }
            StateMsg::Turn => {
                self.take_turn();
                Flow::Continue
            }
            StateMsg::ConfigLoaded { seq, result } => {
                self.config_loaded(seq, *result);
                Flow::Continue
            }
            #[cfg(test)]
            StateMsg::Highlight { pane, on } => {
                self.set_highlight(pane, on);
                Flow::Continue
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
            ClientMessage::Input(bytes) => {
                let actions = self.feed_keys(client, &bytes);
                if let Err(err) = self.act_on(client, actions) {
                    tracing::debug!(%client, "key press failed: {err}");
                }
                Ok(None)
            }
            ClientMessage::Resize(size) => {
                let size = Size::new(size.cols, size.rows);
                let cmd = Command::ResizeClient { client, size };
                self.dispatch(&human(client), cmd).map(reply)
            }
            ClientMessage::Command { args, pane } => {
                Ok(self.command_line_request(client, &args, pane))
            }
        };
        match result {
            Ok(Some(msg @ ServerMessage::Attached { .. })) => {
                self.send_to(client, msg);
                self.send_host_modes(client);
            }
            Ok(Some(msg)) => self.send_to(client, msg),
            Ok(None) => {}
            Err(err) => {
                let message = err.to_string();
                self.send_to(client, ServerMessage::Error { message });
            }
        }
    }

    /// Creates a session and, if asked, attaches the client to it. The reply
    /// is `Attached`, at once, when attaching. Otherwise the client is owed
    /// `SessionCreated`, or the error, once the session's first pane has
    /// started or failed to.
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
        let Outcome::SessionCreated { name, pane, .. } = outcome else {
            return Ok(reply(outcome));
        };
        if !attach {
            self.owe_start_reply(pane, client, StartReply::SessionCreated { name });
            return Ok(None);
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

    /// Takes down the messages whose time is up, and acts on every Escape the
    /// clients held that is now due, as if it had just been typed.
    fn on_deadline(&mut self) {
        self.expire_messages();
        self.expire_syncs();
        for (client, actions) in self.expire_keys() {
            if let Err(err) = self.act_on(client, actions) {
                tracing::debug!(%client, "key press failed: {err}");
            }
        }
    }

    /// Acts on what `client`'s input decoded to, in order, so bytes typed
    /// after a detach go nowhere.
    ///
    /// Shows one failure per batch on the client's screen: the last bound
    /// key's failure, else a busy pane's refusal of typing. Returns that
    /// failure, else the last other failure to forward typing (a pane that
    /// is gone), for the caller to log, never to send back.
    pub(crate) fn act_on(
        &mut self,
        client: ClientId,
        actions: Vec<InputAction>,
    ) -> Result<(), CommandError> {
        let mut failed_key = None;
        let mut refused = None;
        let mut lost = None;
        for action in actions {
            let Some(focus) = self.focus(client) else {
                continue;
            };
            if let InputAction::Mouse(event) = action {
                self.mouse(client, event);
                continue;
            }
            if let InputAction::Focus(gained) = action {
                self.host_focus(client, gained);
                continue;
            }
            let is_key = matches!(action, InputAction::Key { .. });
            let Some(cmd) = self.command_for_action(client, focus, action) else {
                continue;
            };
            // A failure must not stop later actions, such as a detach, so
            // the one to report is kept until every action has run.
            let Err(err) = self.dispatch(&human(client), cmd) else {
                continue;
            };
            if is_key {
                if let Some(replaced) = failed_key.replace(err) {
                    tracing::debug!(%client, "key press failed: {replaced}");
                }
            } else if let (CommandError::PaneBusy(pane), None) = (&err, refused) {
                refused = Some(*pane);
            } else if let Some(dropped) = lost.replace(err) {
                tracing::debug!(%client, "key press failed: {dropped}");
            }
        }
        let busy = refused.map(CommandError::PaneBusy);
        if let (Some(_), Some(busy)) = (&failed_key, &busy) {
            tracing::debug!(%client, "key press failed: {busy}");
        }
        if let Some(err) = failed_key.or(busy) {
            if let Some(lost) = &lost {
                tracing::debug!(%client, "key press failed: {lost}");
            }
            self.show_failed_key(client, &err);
            return Err(err);
        }
        lost.map_or(Ok(()), Err)
    }

    /// The command `action` stands for when `client` is looking at `focus`,
    /// or `None` for a key that is unbound or has nothing to run.
    fn command_for_action(
        &self,
        client: ClientId,
        focus: Focus,
        action: InputAction,
    ) -> Option<Command> {
        match action {
            InputAction::Mouse(_) | InputAction::Focus(_) => None,
            InputAction::Forward(bytes) => Some(Command::SendInput {
                pane: focus.pane,
                bytes,
                typed: true,
            }),
            InputAction::Key { key, table } => {
                let Some(bound) = self.binding(key, table) else {
                    tracing::trace!(?key, ?table, "key is not bound");
                    return None;
                };
                let binding = self.resolve_binding(&bound.binding, focus)?;
                self.command_for_binding(binding, Requester::Attached(client), focus)
            }
        }
    }

    /// The command a resolved `binding` stands for when `requester` is
    /// looking at `focus`, or `None` when it has nothing to run. Key presses
    /// and command lines both come through here.
    pub(crate) fn command_for_binding(
        &self,
        binding: &Binding,
        requester: Requester,
        focus: Focus,
    ) -> Option<Command> {
        let pane = focus.pane;
        match binding {
            Binding::SendPrefix { second } => {
                let byte = if *second {
                    self.prefix2_byte()
                } else {
                    Some(self.prefix_byte())
                };
                byte.map(|byte| Command::SendInput {
                    pane,
                    bytes: vec![byte],
                    typed: true,
                })
            }
            Binding::SendKeys(keys) => send_keys_command(pane, keys, self.pane_modes(pane)?),
            binding => command_for(binding, requester, focus),
        }
    }
}

mod command_line;

#[cfg(test)]
mod tests;
