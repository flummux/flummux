//! A client's outbox: what the state has for one client, waiting for its
//! connection to write it.
//!
//! Messages other than frames queue in order, up to a capacity, and are
//! refused past it. Frames take one slot: a frame the client has not taken
//! yet is replaced by the next one, so a client that falls behind is sent
//! the current screen next instead of every screen it missed. A frame keeps
//! its place among the other messages: it is taken after those queued
//! before it and before those queued after it.
//!
//! Nothing here waits for the client. The state only ever locks the
//! outbox for a push, a swap or a check, and never across an `.await`.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use flummux_protocol::{AgentRequest, ClientMessage, FrameUpdate, ServerMessage};
use tokio::sync::Notify;
#[cfg(test)]
use tokio::sync::mpsc::error::TryRecvError;

/// What became of a message offered to a client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Delivery {
    /// It is queued.
    Sent,
    /// The client is not keeping up; the message was dropped. Frames are
    /// never refused.
    Full,
    /// The client's connection is gone.
    Closed,
}

/// What became of a frame offered to a client. Frames are never refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FrameDelivery {
    /// It is queued, and the client had taken the frame before it.
    Queued,
    /// It is queued in place of a frame the client had not taken.
    Replaced,
    /// The client's connection is gone.
    Closed,
}

/// Whether the state answers `msg` exactly once, through
/// [`OutboxSender::send_answer`], so that its connection reads the next
/// request only once that answer is settled: a `Command`, and an agent's
/// request that [`is_answered_agent_request`] accepts. The connection's
/// reader and the state both decide by this, so every answer it counts is
/// settled.
pub(crate) fn is_answered(msg: &ClientMessage) -> bool {
    match msg {
        ClientMessage::Command { .. } => true,
        ClientMessage::AgentRequest { request, .. } => is_answered_agent_request(request),
        _ => false,
    }
}

/// Whether an agent's `request` is answered in turn: the reads, the paste
/// buffer listing among them, whose replies can carry megabytes. Nothing
/// else is: a request whose reply waits, such as a split's for its new
/// pane to start or a wait's for what it waits for, would hold up every
/// request sent behind it, `Cancel` among them. A read the user is asked about does hold them up, until its
/// prompt ends: at the latest `[agents] confirm-timeout` after a client
/// shows the prompt. A prompt waiting its turn, behind another prompt or a
/// message box, is not yet timed.
pub(crate) fn is_answered_agent_request(request: &AgentRequest) -> bool {
    matches!(
        request,
        AgentRequest::CapturePane { .. }
            | AgentRequest::ListSessions
            | AgentRequest::ListWindows { .. }
            | AgentRequest::ListPanes { .. }
            | AgentRequest::ListBuffers
    )
}

/// An outbox that queues at most `capacity` messages other than frames.
pub(crate) fn channel(capacity: usize) -> (OutboxSender, OutboxReceiver) {
    open(capacity, Frames::Latest)
}

/// An outbox that queues frames in order like every other message, never
/// replaces them and never counts them against `capacity`: what a client
/// that reads each frame at once would see. A frame is never waiting in it.
#[cfg(test)]
pub(crate) fn recording(capacity: usize) -> (OutboxSender, OutboxReceiver) {
    open(capacity, Frames::Every)
}

/// Which frames an outbox keeps.
#[derive(Debug, Clone, Copy)]
enum Frames {
    /// Only the latest: a frame not taken yet is replaced by the next.
    Latest,
    /// Every one, queued in order with the other messages.
    #[cfg(test)]
    Every,
}

/// An outbox holding at most `capacity` messages other than frames, which
/// keeps `frames`.
fn open(capacity: usize, frames: Frames) -> (OutboxSender, OutboxReceiver) {
    let shared = Arc::new(Shared {
        inner: Mutex::new(Inner {
            queue: VecDeque::new(),
            answers: VecDeque::new(),
            answers_settled: 0,
            capacity,
            frame: None,
            refused: false,
            sender_gone: false,
            receiver_gone: false,
            frames,
        }),
        wake: Notify::new(),
    });
    let sender = OutboxSender {
        shared: Arc::clone(&shared),
    };
    (sender, OutboxReceiver { shared })
}

/// The state's end of an outbox.
#[derive(Debug)]
pub(crate) struct OutboxSender {
    shared: Arc<Shared>,
}

impl OutboxSender {
    /// Queues `msg`, which is not a frame, unless `capacity` messages are
    /// already queued. A refusal is remembered for
    /// [`OutboxReceiver::drained_after_refusal`].
    pub(crate) fn send(&self, msg: ServerMessage) -> Delivery {
        self.push(msg, false)
    }

    /// Like [`OutboxSender::send`], for the one reply to a request
    /// [`is_answered`] counts. The answer counts towards
    /// [`OutboxReceiver::answers_settled`] once it has been taken, or at
    /// once if it is refused.
    pub(crate) fn send_answer(&self, msg: ServerMessage) -> Delivery {
        self.push(msg, true)
    }

    /// Queues a [`ServerMessage::Bell`] like [`OutboxSender::send`], unless
    /// one is queued and not taken yet: that one stands for this one too, so
    /// a client that falls behind holds at most one bell.
    pub(crate) fn send_bell(&self) -> Delivery {
        let queued = {
            let inner = self.shared.lock();
            !inner.receiver_gone && inner.queue.contains(&ServerMessage::Bell)
        };
        if queued {
            return Delivery::Sent;
        }
        self.push(ServerMessage::Bell, false)
    }

    /// Queues `msg`, an answer if `answer`, unless the queue is full.
    fn push(&self, msg: ServerMessage, answer: bool) -> Delivery {
        debug_assert!(
            !matches!(msg, ServerMessage::Frame(_)),
            "frames go through send_frame"
        );
        let mut inner = self.shared.lock();
        if inner.receiver_gone {
            return Delivery::Closed;
        }
        if inner.replies_queued() >= inner.capacity {
            inner.refused = true;
            inner.answers_settled += u64::from(answer);
            return Delivery::Full;
        }
        inner.queue.push_back(msg);
        inner.answers.push_back(answer);
        drop(inner);
        self.shared.wake.notify_one();
        Delivery::Sent
    }

    /// Whether the last frame given to [`OutboxSender::send_frame`] has not
    /// been taken yet.
    pub(crate) fn frame_waiting(&self) -> bool {
        self.shared.lock().frame.is_some()
    }

    /// Puts `update` in the frame slot, behind every message queued so far,
    /// replacing a frame still waiting there. Never refused. Whether it
    /// replaced one is decided under the lock that the writer takes a frame
    /// under, so it is never out of date.
    pub(crate) fn send_frame(&self, update: FrameUpdate) -> FrameDelivery {
        let mut inner = self.shared.lock();
        if inner.receiver_gone {
            return FrameDelivery::Closed;
        }
        let replaced = match inner.frames {
            Frames::Latest => {
                let ahead = inner.queue.len();
                inner.frame.replace((ahead, update))
            }
            #[cfg(test)]
            Frames::Every => {
                inner.queue.push_back(ServerMessage::Frame(update));
                inner.answers.push_back(false);
                None
            }
        };
        drop(inner);
        let delivery = if replaced.is_some() {
            FrameDelivery::Replaced
        } else {
            FrameDelivery::Queued
        };
        // Freed outside the lock: a full frame can be large.
        drop(replaced);
        self.shared.wake.notify_one();
        delivery
    }
}

impl Drop for OutboxSender {
    fn drop(&mut self) {
        self.shared.lock().sender_gone = true;
        self.shared.wake.notify_one();
    }
}

/// The connection's end of an outbox.
#[derive(Debug)]
pub(crate) struct OutboxReceiver {
    shared: Arc<Shared>,
}

impl OutboxReceiver {
    /// The next message, waiting for one if none is queued. `None` once the
    /// sender is gone and everything it queued has been taken.
    pub(crate) async fn recv(&mut self) -> Option<ServerMessage> {
        loop {
            {
                let mut inner = self.shared.lock();
                if let Some(msg) = inner.pop() {
                    return Some(msg);
                }
                if inner.sender_gone {
                    return None;
                }
            }
            self.shared.wake.notified().await;
        }
    }

    /// The next message if one is queued, like `mpsc::Receiver::try_recv`.
    #[cfg(test)]
    pub(crate) fn try_recv(&mut self) -> Result<ServerMessage, TryRecvError> {
        let mut inner = self.shared.lock();
        match inner.pop() {
            Some(msg) => Ok(msg),
            None if inner.sender_gone => Err(TryRecvError::Disconnected),
            None => Err(TryRecvError::Empty),
        }
    }

    /// How many answers to requests [`is_answered`] counts have been
    /// settled: taken from the outbox, so written once the message taken
    /// last has been, or refused for want of room. The connection reads a
    /// client's next request only once every counted request it passed on
    /// is settled, so this must count every answer, whatever became of it.
    pub(crate) fn answers_settled(&self) -> u64 {
        self.shared.lock().answers_settled
    }

    /// Whether the queue has emptied since a message was refused for want
    /// of room. True once each time it empties after refusals, so the state
    /// is woken once to offer again what it was refused.
    pub(crate) fn drained_after_refusal(&self) -> bool {
        let mut inner = self.shared.lock();
        let drained = inner.refused && inner.queue.is_empty();
        if drained {
            inner.refused = false;
        }
        drained
    }
}

impl Drop for OutboxReceiver {
    fn drop(&mut self) {
        self.shared.lock().receiver_gone = true;
    }
}

/// What both ends of an outbox share.
#[derive(Debug)]
struct Shared {
    /// The outbox's contents and flags.
    inner: Mutex<Inner>,
    /// Woken on every push and when the sender goes. Its stored permit
    /// keeps a push made before the receiver waits from being missed.
    wake: Notify,
}

impl Shared {
    /// Locks the outbox, taking a poisoned lock as it is.
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What an outbox holds, behind its lock.
#[derive(Debug)]
struct Inner {
    /// Messages in the order they were sent; frames too when every frame
    /// is kept.
    queue: VecDeque<ServerMessage>,
    /// For each message in `queue`, whether it is an answer to a request
    /// [`is_answered`] counts.
    answers: VecDeque<bool>,
    /// How many answers have been taken from `queue` or refused.
    answers_settled: u64,
    /// How many messages other than frames `queue` may hold.
    capacity: usize,
    /// The waiting frame, and how many queued messages go before it.
    frame: Option<(usize, FrameUpdate)>,
    /// Whether a message was refused since the queue was last empty.
    refused: bool,
    /// Whether the state dropped its end.
    sender_gone: bool,
    /// Whether the connection dropped its end.
    receiver_gone: bool,
    /// Whether frames use the slot or queue like other messages.
    frames: Frames,
}

impl Inner {
    /// How many messages other than frames are queued.
    fn replies_queued(&self) -> usize {
        match self.frames {
            Frames::Latest => self.queue.len(),
            #[cfg(test)]
            Frames::Every => self
                .queue
                .iter()
                .filter(|msg| !matches!(msg, ServerMessage::Frame(_)))
                .count(),
        }
    }

    /// Takes the next message: the waiting frame once every message queued
    /// before it has gone, otherwise the head of the queue.
    fn pop(&mut self) -> Option<ServerMessage> {
        match &mut self.frame {
            Some((0, _)) => self
                .frame
                .take()
                .map(|(_, update)| ServerMessage::Frame(update)),
            Some((ahead, _)) => {
                *ahead -= 1;
                self.pop_queued()
            }
            None => self.pop_queued(),
        }
    }

    /// Takes the head of the queue, settling it if it is an answer.
    fn pop_queued(&mut self) -> Option<ServerMessage> {
        let msg = self.queue.pop_front()?;
        if self.answers.pop_front() == Some(true) {
            self.answers_settled += 1;
        }
        Some(msg)
    }
}

#[cfg(test)]
mod tests {
    use flummux_protocol::{
        Cursor, CursorStyle, DetachReason, PanesOf, Size, SplitAxis, TermModes, WindowsOf,
    };

    use super::*;

    /// `request` as an agent's request.
    fn agent(request: AgentRequest) -> ClientMessage {
        ClientMessage::AgentRequest { id: 1, request }
    }

    #[test]
    fn the_requests_answered_in_turn() {
        let command = ClientMessage::Command {
            args: vec!["list-sessions".to_owned()],
            pane: None,
        };
        let capture = AgentRequest::CapturePane {
            pane: None,
            start: None,
            end: None,
            styles: false,
        };
        let reads = [
            capture,
            AgentRequest::ListSessions,
            AgentRequest::ListWindows {
                scope: WindowsOf::All,
            },
            AgentRequest::ListPanes {
                scope: PanesOf::All,
            },
        ];
        let answered = std::iter::once(command).chain(reads.map(agent));
        for msg in answered {
            assert!(is_answered(&msg), "{msg:?} is answered in turn");
        }
        let split = AgentRequest::SplitPane {
            pane: None,
            axis: SplitAxis::LeftRight,
            command: None,
            cwd: None,
            focus: false,
        };
        let keys = AgentRequest::SendKeys {
            pane: None,
            keys: Vec::new(),
        };
        let wait = AgentRequest::WaitPane {
            pane: None,
            pattern: None,
            quiet_ms: None,
            until_exit: false,
            timeout_ms: 1000,
            after: None,
        };
        let others = [
            agent(split),
            agent(keys),
            agent(AgentRequest::KillServer),
            agent(wait),
            agent(AgentRequest::Cancel { id: 0 }),
            ClientMessage::AgentHello {
                origin_pane: None,
                name: None,
            },
            ClientMessage::Input(b"x".to_vec()),
            ClientMessage::Resize(Size::new(80, 24)),
            ClientMessage::Hello { version: 6 },
        ];
        for msg in others {
            assert!(!is_answered(&msg), "{msg:?} is not answered in turn");
        }
    }

    /// A message that is not a frame, told apart by `n`.
    fn c(n: u16) -> ServerMessage {
        ServerMessage::Error {
            message: n.to_string(),
        }
    }

    /// A frame update told apart by `n`.
    fn f(n: u16) -> FrameUpdate {
        FrameUpdate {
            size: Size::new(n, 1),
            full: false,
            runs: Vec::new(),
            cursor: Cursor {
                row: 0,
                col: 0,
                visible: true,
                style: CursorStyle::default(),
            },
            modes: TermModes::default(),
        }
    }

    /// The frame `f(n)` as a message.
    fn frame(n: u16) -> ServerMessage {
        ServerMessage::Frame(f(n))
    }

    #[test]
    fn an_answer_is_settled_once_taken_or_refused() {
        let (tx, mut rx) = channel(2);
        assert_eq!(tx.send(c(1)), Delivery::Sent);
        assert_eq!(tx.send_answer(c(2)), Delivery::Sent);
        assert_eq!(rx.answers_settled(), 0, "queued answers are not settled");
        assert_eq!(tx.send_answer(c(3)), Delivery::Full);
        assert_eq!(rx.answers_settled(), 1, "a refused answer is settled");
        assert_eq!(rx.try_recv(), Ok(c(1)));
        assert_eq!(rx.answers_settled(), 1, "other messages do not count");
        assert_eq!(rx.try_recv(), Ok(c(2)));
        assert_eq!(rx.answers_settled(), 2);
    }

    /// One thing sent to an outbox.
    #[derive(Clone, Copy)]
    enum Step {
        /// `c(n)`, a message that is not a frame.
        C(u16),
        /// `f(n)`, a frame.
        F(u16),
    }

    /// Sends `steps` to `tx` in order.
    fn send_all(tx: &OutboxSender, steps: &[Step]) {
        for step in steps {
            match *step {
                Step::C(n) => {
                    tx.send(c(n));
                }
                Step::F(n) => {
                    tx.send_frame(f(n));
                }
            }
        }
    }

    /// Everything `rx` holds now.
    fn taken(rx: &mut OutboxReceiver) -> Vec<ServerMessage> {
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    }

    /// What a new outbox with room to spare holds after `steps`.
    fn received_after(steps: &[Step]) -> Vec<ServerMessage> {
        let (tx, mut rx) = channel(4);
        send_all(&tx, steps);
        taken(&mut rx)
    }

    #[test]
    fn a_new_frame_replaces_one_not_yet_taken() {
        let (tx, mut rx) = channel(4);
        assert_eq!(tx.send_frame(f(1)), FrameDelivery::Queued);
        for n in 2..=100 {
            assert_eq!(tx.send_frame(f(n)), FrameDelivery::Replaced);
        }
        assert!(tx.frame_waiting());
        assert_eq!(rx.try_recv(), Ok(frame(100)));
        assert_eq!(rx.try_recv(), Err(TryRecvError::Empty));
        assert!(!tx.frame_waiting());
        assert_eq!(
            tx.send_frame(f(101)),
            FrameDelivery::Queued,
            "100 was taken"
        );
    }

    /// One test per ordering rule, each checking what a new outbox holds
    /// after its steps, so each rule's test is named after it.
    macro_rules! order_tests {
        ($($name:ident: [$($step:expr),*] => [$($received:expr),*],)*) => {
            $(
                #[test]
                fn $name() {
                    assert_eq!(received_after(&[$($step),*]), [$($received),*]);
                }
            )*
        };
    }

    order_tests! {
        replies_keep_their_order_and_a_frame_its_place_among_them:
            [Step::C(1), Step::F(1), Step::C(2)] => [c(1), frame(1), c(2)],
        a_replaced_frame_goes_behind_the_replies_queued_since:
            [Step::F(1), Step::C(1), Step::F(2)] => [c(1), frame(2)],
    }

    #[test]
    fn a_bell_not_yet_taken_stands_for_the_next() {
        let (tx, mut rx) = channel(4);
        assert_eq!(tx.send_bell(), Delivery::Sent);
        assert_eq!(tx.send(c(1)), Delivery::Sent);
        assert_eq!(tx.send_bell(), Delivery::Sent);
        assert_eq!(taken(&mut rx), [ServerMessage::Bell, c(1)]);
        assert_eq!(tx.send_bell(), Delivery::Sent);
        assert_eq!(taken(&mut rx), [ServerMessage::Bell]);
    }

    #[test]
    fn replies_past_capacity_are_refused_but_frames_are_not() {
        let (tx, _rx) = channel(2);
        let sent: Vec<_> = (1..=3).map(|n| tx.send(c(n))).collect();
        assert_eq!(sent, [Delivery::Sent, Delivery::Sent, Delivery::Full]);
        assert_eq!(tx.send_frame(f(1)), FrameDelivery::Queued);
    }

    #[tokio::test]
    async fn a_frame_waiting_before_detached_is_written_before_it() {
        let (tx, mut rx) = channel(4);
        tx.send_frame(f(1));
        let reason = DetachReason::SessionExited;
        let detached = ServerMessage::Detached { reason };
        tx.send(detached.clone());
        drop(tx);
        assert_eq!(rx.recv().await, Some(frame(1)));
        assert_eq!(rx.recv().await, Some(detached));
        assert_eq!(rx.recv().await, None);
    }

    #[tokio::test]
    async fn what_is_queued_is_received_after_the_sender_drops() {
        let (tx, mut rx) = channel(4);
        send_all(&tx, &[Step::C(1), Step::F(1)]);
        drop(tx);
        assert_eq!(rx.recv().await, Some(c(1)));
        assert_eq!(rx.recv().await, Some(frame(1)));
        assert_eq!(rx.recv().await, None);
    }

    #[test]
    fn a_dropped_receiver_closes_the_outbox() {
        let (tx, rx) = channel(4);
        drop(rx);
        assert_eq!(tx.send(c(1)), Delivery::Closed);
        assert_eq!(tx.send_frame(f(1)), FrameDelivery::Closed);
    }

    #[test]
    fn drained_after_refusal_reports_once() {
        let (tx, mut rx) = channel(1);
        tx.send(c(1));
        assert_eq!(tx.send(c(2)), Delivery::Full);
        assert!(!rx.drained_after_refusal(), "c1 is still queued");
        assert_eq!(rx.try_recv(), Ok(c(1)));
        assert!(rx.drained_after_refusal());
        assert!(!rx.drained_after_refusal(), "reported once");
    }

    #[tokio::test]
    async fn recv_waits_for_a_message() {
        let (tx, mut rx) = channel(4);
        let waiting = tokio::spawn(async move { rx.recv().await });
        tokio::task::yield_now().await;
        tx.send(c(1));
        let received = waiting.await.expect("the receiving task ran");
        assert_eq!(received, Some(c(1)));
    }

    #[tokio::test(start_paused = true)]
    async fn dropping_the_sender_ends_a_waiting_recv() {
        let (tx, mut rx) = channel(4);
        let waiting = tokio::spawn(async move { rx.recv().await });
        tokio::task::yield_now().await;
        drop(tx);
        let received = tokio::time::timeout(std::time::Duration::from_secs(1), waiting)
            .await
            .expect("the waiting recv is woken")
            .expect("the receiving task ran");
        assert_eq!(received, None);
    }

    #[test]
    fn the_recording_outbox_keeps_every_frame() {
        let (tx, mut rx) = recording(1);
        send_all(&tx, &[Step::F(1), Step::C(1), Step::F(2)]);
        assert!(!tx.frame_waiting());
        assert_eq!(taken(&mut rx), [frame(1), c(1), frame(2)]);
        assert!(!tx.frame_waiting());
    }
}
