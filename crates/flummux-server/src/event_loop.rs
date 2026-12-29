//! The state actor: one task owns the [`State`] and handles every client
//! request and pane event in turn, so the state needs no locks.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use flummux_protocol::{ClientMessage, Size};
use tokio::sync::mpsc::{
    self,
    error::{TryRecvError, TrySendError},
};
use tokio::sync::watch;
use tokio::time::{Instant, MissedTickBehavior};

use crate::local_time::Zone;
use crate::model::{ClientId, PaneId};
use crate::outbox::OutboxSender;
use crate::peer::Lineage;
use crate::pty::{PaneEvent, ProcessProbe, SpawnError};
use crate::render::TICK_MS;
use crate::settings::{LoadError, LoadedConfig};
use crate::state::{State, StatusReport, Ticket, WaitReport};

/// How many messages may queue for the state task. Pane output takes at most
/// one slot per pane, because a pane's reader has one read in flight (see
/// `read_task`), and a wait's search reports take at most one: a match ends
/// its matcher, and one that caught up is sent nothing more until the state
/// has taken its report. So a flood fills the inbox only when more than
/// `INBOX` panes and waits report at once: a keystroke waits behind at most
/// one read per pane with output and one search report per wait.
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
const TICK: Duration = Duration::from_millis(TICK_MS);

/// Something for the state task to handle.
#[derive(Debug)]
pub(crate) enum StateMsg {
    /// A client finished its handshake. Sent only after a successful one.
    ClientConnected {
        /// The client's id.
        client: ClientId,
        /// Its outbox, of capacity [`OUTBOX`].
        tx: OutboxSender,
        /// The process that connected, or `None` if it could not be read.
        peer: Option<Lineage>,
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
    /// The client that started this server is connected to a server, this
    /// one or another, or gone. Sent once every connection made before that
    /// is counted as pending.
    StarterGone,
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
    /// A configuration was loaded, or could not be.
    ConfigLoaded {
        /// The request it answers.
        seq: u64,
        /// The configuration and its file, or why there is none.
        result: Box<Result<LoadedConfig, LoadError>>,
    },
    /// A pane's process started, or could not be.
    PaneStarted {
        /// The pane it is for.
        pane: PaneId,
        /// What names its foreground process, or why it did not start.
        result: Result<Box<dyn ProcessProbe>, SpawnError>,
    },
    /// The directory a respawn waits for was checked.
    DirectoryChecked {
        /// The pane to be respawned there.
        pane: PaneId,
        /// Which check it was.
        id: u64,
        /// Whether a process can start in it, or why not.
        result: Result<(), SpawnError>,
    },
    /// A wait's matcher found its pattern, or caught up after falling
    /// behind.
    WaitSearched(WaitReport),
    /// A listing of what agents did was written, or could not be.
    ActivityWritten {
        /// The request it answers.
        ticket: Ticket,
        /// The whole text, or why there is none.
        result: Result<String, String>,
    },
    /// The system's time zone was read for a view of what agents did.
    ZoneRead {
        /// The client whose screen shows the view.
        client: ClientId,
        /// The zone.
        zone: Zone,
    },
    /// Status bar work ended.
    Status(StatusReport),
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
    pub(crate) fn count(&self) -> usize {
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
pub(crate) enum Flow {
    /// Keep going.
    Continue,
    /// A client or session went away, or the client that started the server
    /// did; stop if nothing is left.
    Removed,
    /// Stop now.
    Stop,
}

/// Runs the state until it is empty or told to shut down.
///
/// The server only exits when an event leaves the state empty, or finds it
/// empty once the client that started the server is gone
/// ([`StateMsg::StarterGone`]), never merely because it starts empty: the
/// first client connects after the loop starts. Even then it waits for
/// connections that are still [`Pending`], and for registrations already in
/// the inbox, since those clients are about to appear in the state.
///
/// `outlet` is where the results of [`Effect`](crate::state::Effect)s are
/// posted, and what the status runs they start watch to know when to stop.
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
/// turn each newly arrived read ahead of it takes as it is handled. While a
/// backlog is left, the loop yields to the runtime between batches and then
/// goes on at once: with the next message if there is one, else with a
/// [`StateMsg::Turn`].
///
/// After each batch `animating` is set to whether the state needs ticks, for
/// [`tick_while_animating`]; receivers are woken only when that changes.
pub(crate) async fn run_state(
    mut state: State,
    mut rx: mpsc::Receiver<StateMsg>,
    pending: Pending,
    animating: watch::Sender<bool>,
    outlet: Outlet,
) {
    // Remembered across wake-ups: a removal emptied the state, or the starter
    // went and left it empty, and the server is waiting for pending
    // connections to decide whether to exit.
    let mut candidate = false;
    while let Some(msg) = next_message(state.until_deadline(), state.has_backlog(), &mut rx).await {
        let started = state.now();
        let deadline = matches!(msg, StateMsg::Deadline);
        let mut flow = match msg {
            // `drain_queued` takes this turn, so that a message comes next.
            StateMsg::Turn => Flow::Continue,
            msg => handle_one(&mut state, msg, &outlet),
        };
        if flow != Flow::Stop && !deadline {
            flow = flow.max(drain_queued(&mut state, &mut rx, &outlet, started));
        }
        // Before the server stops, the last frames go out.
        render(&mut state, flow, &mut candidate);
        if flow == Flow::Stop {
            return;
        }
        if candidate && may_exit(&mut state, &mut rx, &pending, &mut candidate, &outlet) {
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
/// dropped, which only makes the pulse less smooth, as it still ends by the
/// clock, while waiting could hold up the messages that do need handling.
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

/// Handles one message and starts the work it queued, without rendering.
fn handle_one(state: &mut State, msg: StateMsg, outlet: &Outlet) -> Flow {
    let flow = state.handle(msg);
    run_effects(state, outlet);
    flow
}

/// Takes turns of pane output and handles the messages already queued in
/// `rx`, without rendering, until neither is left, a message stops the
/// loop, a deadline is due, which is handled and ends the batch, or a frame
/// is due for changes that began at `started`. The deadline is checked
/// before each turn and each message, ahead of the frame gap, so a timer is
/// acted on at most one step late and drawn by the render that ends the
/// batch. Turns and
/// messages alternate, a turn first; when one runs out the other goes on
/// alone. Returns the batch's flow: [`Flow::Stop`] if any message stopped,
/// else [`Flow::Removed`] if any removed, else [`Flow::Continue`]. Turns and
/// messages left wait for the next batch.
fn drain_queued(
    state: &mut State,
    rx: &mut mpsc::Receiver<StateMsg>,
    outlet: &Outlet,
    started: std::time::Instant,
) -> Flow {
    let mut flow = Flow::Continue;
    while flow != Flow::Stop {
        // The deadline comes before the frame gap: when both are up, the
        // render that ends this batch must show the timer's effect.
        if state.deadline_due() {
            flow = flow.max(handle_one(state, StateMsg::Deadline, outlet));
            break;
        }
        if state.frame_due(started) {
            break;
        }
        let turned = state.has_backlog();
        if turned {
            state.take_turn();
            run_effects(state, outlet);
            if state.deadline_due() {
                continue;
            }
        }
        match rx.try_recv() {
            Ok(msg) => flow = flow.max(handle_one(state, msg, outlet)),
            Err(_) if turned => {}
            Err(_) => break,
        }
    }
    flow
}

/// Sends the frames owed for a batch whose flow was `flow`. If that is
/// [`Flow::Removed`], or the render dropped a client, sets `candidate` to
/// whether the state is empty.
fn render(state: &mut State, flow: Flow, candidate: &mut bool) {
    // Rendering can find closed outboxes and remove those clients too.
    let dropped = state.render_dirty();
    if flow == Flow::Removed || dropped {
        *candidate = state.is_empty();
    }
}

/// Whether a server that is a `candidate` may now exit. Clears `candidate`
/// if the state has filled again.
///
/// A pending connection counts as a client. At zero, everything that ever
/// registered is already in the inbox, so draining it settles the question.
fn may_exit(
    state: &mut State,
    rx: &mut mpsc::Receiver<StateMsg>,
    pending: &Pending,
    candidate: &mut bool,
    outlet: &Outlet,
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
        let flow = handle_one(state, msg, outlet);
        render(state, flow, candidate);
        if flow == Flow::Stop {
            return true;
        }
    }
}

mod agent;
mod command_line;
mod effects;
mod new_session;
mod request;

pub(crate) use effects::Outlet;
pub(crate) use effects::pty_state;
use effects::run_effects;

#[cfg(test)]
mod tests;
