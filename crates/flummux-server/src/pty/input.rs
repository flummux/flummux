//! A pane's input backlog: the writes queued for its writer task, bounded,
//! for each kind of write, by their total size in bytes.
//!
//! Typed input and the terminal's replies to the program's queries (such as
//! cursor position reports) share one queue, so the writer delivers every
//! write whole and in the order it was queued, and a reply never lands inside
//! another write. Each kind is counted against a byte budget of its own: typed
//! input the program has not read can never crowd out a reply it is waiting
//! for, and a program that keeps asking without reading can never take typed
//! input's room.
//!
//! The state side never waits. [`Backlog::write`] and [`Backlog::reply`] queue
//! a write or refuse it at once, so a program that is not reading its input
//! can never stall the state task. Both ends hold the lock only for a push
//! (amortised constant time: now and then the queue's slots grow), a pop or a
//! flag, and queued writes are freed after it is released, so neither end
//! holds up the other for long. The backlog carries writes only: a pane's size
//! travels on its own channel, so queued input never delays a resize.

use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::Notify;

use super::REPLY_BACKLOG;

/// A backlog that holds at most `limit` bytes of queued typed input and
/// [`REPLY_BACKLOG`] bytes of queued replies, as its writing and draining
/// ends.
pub(crate) fn channel(limit: usize) -> (Backlog, Drain) {
    let shared = Arc::new(Shared {
        queue: Mutex::new(Queue {
            writes: VecDeque::new(),
            input: Budget::new(limit),
            replies: Budget::new(REPLY_BACKLOG),
            open: true,
        }),
        ready: Notify::new(),
    });
    let drain = Drain {
        shared: Arc::clone(&shared),
    };
    (Backlog { shared }, drain)
}

/// Why [`Backlog::write`] or [`Backlog::reply`] refused a write. Nothing of
/// a refused write is queued.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// The write would take its kind's budget past its bound.
    Full,
    /// The draining end is gone.
    Gone,
}

/// The state's end of a pane's backlog. Dropping it frees what is queued and
/// ends the [`Drain`].
#[derive(Debug)]
pub(crate) struct Backlog {
    shared: Arc<Shared>,
}

impl Backlog {
    /// Queues typed input `bytes` behind every write already queued, without
    /// waiting, counted against the `limit` given to [`channel`]. An empty
    /// write queues nothing.
    ///
    /// # Errors
    ///
    /// [`Refused::Full`] when the typed input queued would exceed `limit`,
    /// and [`Refused::Gone`] once the [`Drain`] is dropped. Either way,
    /// nothing of `bytes` is queued and what was queued stays as it was.
    pub(crate) fn write(&self, bytes: Vec<u8>) -> Result<(), Refused> {
        self.push(Kind::Input, bytes)
    }

    /// Queues the terminal's replies `bytes` behind every write already
    /// queued, typed or reply, without waiting, counted against
    /// [`REPLY_BACKLOG`] rather than typed input's bound. An empty reply
    /// queues nothing.
    ///
    /// # Errors
    ///
    /// [`Refused::Full`] when the replies queued would exceed
    /// [`REPLY_BACKLOG`], and [`Refused::Gone`] once the [`Drain`] is
    /// dropped. Either way, nothing of `bytes` is queued (a reply is never
    /// cut short) and what was queued stays as it was.
    pub(crate) fn reply(&self, bytes: Vec<u8>) -> Result<(), Refused> {
        self.push(Kind::Reply, bytes)
    }

    /// Queues `bytes` as a write of `kind`, if its kind's budget has room.
    fn push(&self, kind: Kind, bytes: Vec<u8>) -> Result<(), Refused> {
        let mut queue = self.shared.lock();
        if !queue.open {
            return Err(Refused::Gone);
        }
        if bytes.is_empty() {
            return Ok(());
        }
        queue.budget(kind).take(bytes.len())?;
        queue.writes.push_back((kind, bytes));
        drop(queue);
        self.shared.ready.notify_one();
        Ok(())
    }
}

impl Drop for Backlog {
    fn drop(&mut self) {
        self.shared.close();
        self.shared.ready.notify_one();
    }
}

/// The writer's end of a pane's backlog. Dropping it frees what is queued
/// and refuses any further write.
#[derive(Debug)]
pub(crate) struct Drain {
    shared: Arc<Shared>,
}

impl Drain {
    /// The oldest queued write, typed or reply, if there is one, without
    /// waiting.
    pub(crate) fn try_recv(&mut self) -> Option<Vec<u8>> {
        let mut queue = self.shared.lock();
        let (kind, bytes) = queue.writes.pop_front()?;
        queue.budget(kind).give_back(bytes.len());
        Some(bytes)
    }

    /// The oldest queued write, waiting for one; `None` once the [`Backlog`]
    /// is dropped.
    ///
    /// Cancel safe: a write is taken from the queue only when this returns.
    pub(crate) async fn recv(&mut self) -> Option<Vec<u8>> {
        let shared = Arc::clone(&self.shared);
        loop {
            // `notify_one` leaves a permit when nobody waits yet, so a write
            // queued, or the backlog dropped, between the checks and the
            // await still wakes this.
            let ready = shared.ready.notified();
            if let Some(bytes) = self.try_recv() {
                return Some(bytes);
            }
            if !shared.lock().open {
                return None;
            }
            ready.await;
        }
    }
}

impl Drop for Drain {
    fn drop(&mut self) {
        self.shared.close();
    }
}

/// What both ends of a backlog share.
#[derive(Debug)]
struct Shared {
    queue: Mutex<Queue>,
    /// Woken when a write is queued or the [`Backlog`] drops.
    ready: Notify,
}

impl Shared {
    /// The queue, also after a thread panicked while holding it: every
    /// change to it is completed before the lock is released, so it is
    /// never left half-changed.
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Frees every queued write and marks the backlog closed.
    fn close(&self) {
        let mut queue = self.lock();
        let writes = std::mem::take(&mut queue.writes);
        queue.input.used = 0;
        queue.replies.used = 0;
        queue.open = false;
        // The writes are freed only after the lock is released, so the other
        // end never waits on the freeing.
        drop(queue);
        drop(writes);
    }
}

/// What a queued write is, which says whose budget it counts against.
#[derive(Debug, Clone, Copy)]
enum Kind {
    /// Input typed into the pane.
    Input,
    /// The terminal's replies to the program's queries.
    Reply,
}

/// The bytes of one kind of write that are queued, and their bound.
#[derive(Debug)]
struct Budget {
    /// The total length of the queued writes of this kind.
    used: usize,
    /// The most `used` may reach.
    limit: usize,
}

impl Budget {
    /// An unused budget of `limit` bytes.
    fn new(limit: usize) -> Budget {
        Budget { used: 0, limit }
    }

    /// Counts `len` more bytes as queued, if they fit.
    fn take(&mut self, len: usize) -> Result<(), Refused> {
        if len > self.limit - self.used {
            return Err(Refused::Full);
        }
        self.used += len;
        Ok(())
    }

    /// Counts `len` bytes, taken earlier, as no longer queued.
    fn give_back(&mut self, len: usize) {
        self.used -= len;
    }
}

/// The queued writes and the budgets they count against.
struct Queue {
    /// Oldest first, each with its kind.
    writes: VecDeque<(Kind, Vec<u8>)>,
    /// Typed input's budget.
    input: Budget,
    /// The replies' budget.
    replies: Budget,
    /// Whether both ends are still there.
    open: bool,
}

impl Queue {
    /// The budget writes of `kind` count against.
    fn budget(&mut self, kind: Kind) -> &mut Budget {
        match kind {
            Kind::Input => &mut self.input,
            Kind::Reply => &mut self.replies,
        }
    }
}

impl fmt::Debug for Queue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Queue")
            .field("writes", &self.writes.len())
            .field("input", &self.input)
            .field("replies", &self.replies)
            .field("open", &self.open)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::time::timeout;

    use super::*;
    use crate::pty::{INPUT_BACKLOG, REPLY_BACKLOG};

    /// Only a guard against hangs: every wait below ends on a condition.
    const GUARD: Duration = Duration::from_secs(10);

    fn drain_all(drain: &mut Drain) -> Vec<Vec<u8>> {
        std::iter::from_fn(|| drain.try_recv()).collect()
    }

    #[test]
    fn writes_come_out_in_order() {
        let (backlog, mut drain) = channel(16);
        backlog.write(b"a".to_vec()).unwrap();
        backlog.write(b"b".to_vec()).unwrap();
        assert_eq!(drain_all(&mut drain), [b"a", b"b"]);
        assert_eq!(drain.try_recv(), None);
    }

    #[test]
    fn a_write_past_the_limit_is_refused_whole_and_leaves_the_backlog_intact() {
        let (backlog, mut drain) = channel(8);
        backlog.write(vec![1; 5]).unwrap();
        assert_eq!(backlog.write(vec![2; 4]), Err(Refused::Full));
        backlog.write(vec![3; 3]).unwrap();
        assert_eq!(drain_all(&mut drain), [vec![1; 5], vec![3; 3]]);
        backlog.write(vec![4; 8]).unwrap();

        let (backlog, _drain) = channel(8);
        assert_eq!(backlog.write(vec![5; 9]), Err(Refused::Full));
    }

    #[test]
    fn an_empty_write_queues_nothing() {
        let (backlog, mut drain) = channel(8);
        backlog.write(Vec::new()).unwrap();
        assert_eq!(drain.try_recv(), None);
    }

    #[tokio::test]
    async fn dropping_the_backlog_frees_the_queue_and_ends_the_drain() {
        let (backlog, mut drain) = channel(8);
        backlog.write(b"x".to_vec()).unwrap();
        drop(backlog);
        assert_eq!(drain.try_recv(), None);
        assert_eq!(drain.recv().await, None);
    }

    #[test]
    fn dropping_the_drain_refuses_further_input() {
        let (backlog, drain) = channel(8);
        drop(drain);
        assert_eq!(backlog.write(b"x".to_vec()), Err(Refused::Gone));
    }

    /// What a [`Drain::recv`] that is already waiting returns once `then`
    /// has run.
    async fn waiting_recv(mut drain: Drain, then: impl FnOnce()) -> Option<Vec<u8>> {
        let received = tokio::spawn(async move { drain.recv().await });
        // Tests run on one thread: this lets the task start waiting first.
        tokio::task::yield_now().await;
        then();
        let received = timeout(GUARD, received).await.expect("woken in time");
        received.expect("the task does not panic")
    }

    #[tokio::test]
    async fn recv_wakes_for_a_later_write() {
        let (backlog, drain) = channel(8);
        let write = || backlog.write(b"x".to_vec()).unwrap();
        assert_eq!(waiting_recv(drain, write).await, Some(b"x".to_vec()));
    }

    #[tokio::test]
    async fn recv_ends_when_the_backlog_drops_while_it_waits() {
        let (backlog, drain) = channel(8);
        assert_eq!(waiting_recv(drain, || drop(backlog)).await, None);
    }

    #[test]
    fn a_reply_is_queued_while_input_is_at_its_bound() {
        let (backlog, mut drain) = channel(2);
        backlog.write(b"ab".to_vec()).unwrap();
        backlog.reply(b"R".to_vec()).unwrap();
        assert_eq!(backlog.write(b"c".to_vec()), Err(Refused::Full));
        backlog.write(Vec::new()).unwrap();
        assert_eq!(drain_all(&mut drain), [b"ab".to_vec(), b"R".to_vec()]);
        backlog.write(b"cd".to_vec()).unwrap();
    }

    #[test]
    fn replies_past_their_bound_are_refused_whole_and_leave_input_its_room() {
        let (backlog, mut drain) = channel(8);
        backlog.reply(vec![1; REPLY_BACKLOG - 1]).unwrap();
        assert_eq!(backlog.reply(vec![2; 2]), Err(Refused::Full));
        backlog.reply(vec![3; 1]).unwrap();
        backlog.write(vec![4; 8]).unwrap();
        assert_eq!(
            drain_all(&mut drain),
            [vec![1; REPLY_BACKLOG - 1], vec![3; 1], vec![4; 8]]
        );
        backlog.reply(vec![5; REPLY_BACKLOG]).unwrap();
        backlog.write(vec![6; 8]).unwrap();
    }

    #[test]
    fn replies_and_input_come_out_in_the_order_queued() {
        let (backlog, mut drain) = channel(64);
        backlog.write(b"\x1b[200~ab".to_vec()).unwrap();
        backlog.reply(b"\x1b[1;1R".to_vec()).unwrap();
        backlog.write(b"cd\x1b[201~".to_vec()).unwrap();
        assert_eq!(
            drain_all(&mut drain),
            [
                b"\x1b[200~ab".to_vec(),
                b"\x1b[1;1R".to_vec(),
                b"cd\x1b[201~".to_vec()
            ]
        );
    }

    #[test]
    fn dropping_the_drain_refuses_replies() {
        let (backlog, drain) = channel(8);
        drop(drain);
        assert_eq!(backlog.reply(b"R".to_vec()), Err(Refused::Gone));
    }

    #[test]
    fn the_bound_holds_the_largest_message() {
        assert!(INPUT_BACKLOG >= usize::try_from(flummux_protocol::MAX_MESSAGE_LEN).unwrap());
    }
}
