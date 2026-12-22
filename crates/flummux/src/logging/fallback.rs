//! Where the server's records go when its log file refuses them: an output,
//! its stderr, that may be stuck.
//!
//! A write to a pipe that nobody reads, or to a stopped terminal, can block
//! for ever, so a thread that does nothing else does the writing. Nothing here
//! may panic, or make the thread that logs wait without a limit. That thread
//! waits at all because it may be a crashing server's, which exits right after
//! its panic hook: a record not yet written then would be lost.

use std::io::{self, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, channel, sync_channel};
use std::thread;
use std::time::Duration;

/// How long a record may hold up the thread that logs it.
const PATIENCE: Duration = Duration::from_secs(2);

/// How many records are kept for an output that is stuck.
const QUEUE: usize = 64;

/// A record to write, and where to say that it has been dealt with.
struct Queued {
    record: Vec<u8>,
    done: Sender<()>,
}

/// An output written to by a thread of its own, which ends when this is
/// dropped and the queued records are written.
pub(super) struct Fallback {
    queue: SyncSender<Queued>,
    used: AtomicBool,
    stuck: Arc<AtomicBool>,
}

impl Fallback {
    /// Starts the thread that writes to `out`.
    ///
    /// # Errors
    ///
    /// Fails if the thread cannot be started.
    pub(super) fn start(out: impl Write + Send + 'static) -> io::Result<Fallback> {
        let (queue, records) = sync_channel(QUEUE);
        let stuck = Arc::new(AtomicBool::new(false));
        let moving = Arc::clone(&stuck);
        thread::Builder::new()
            .name("log-fallback".to_owned())
            .spawn(move || write_records(out, &records, &moving))?;
        Ok(Fallback {
            queue,
            used: AtomicBool::new(false),
            stuck,
        })
    }

    /// Hands `record` to the output and waits until it is written, for at most
    /// [`PATIENCE`], and not at all while an earlier record is stuck. A record
    /// that the output refuses, or that finds the queue full, is dropped.
    pub(super) fn write(&self, record: &[u8]) {
        self.used.store(true, Ordering::Release);
        let Some(written) = self.enqueue(record) else {
            return;
        };
        if written.recv_timeout(PATIENCE) == Err(RecvTimeoutError::Timeout) {
            self.stuck.store(true, Ordering::Release);
        }
    }

    /// Queues `record` and returns what tells that it is written, or nothing
    /// if it is not to be waited for: it found the queue full, or an earlier
    /// record is stuck.
    fn enqueue(&self, record: &[u8]) -> Option<Receiver<()>> {
        let (done, written) = channel();
        let queued = Queued {
            record: record.to_vec(),
            done,
        };
        let waits = self.queue.try_send(queued).is_ok() && !self.stuck.load(Ordering::Acquire);
        waits.then_some(written)
    }

    /// Whether a record was ever handed to [`Fallback::write`].
    pub(super) fn used(&self) -> bool {
        self.used.load(Ordering::Acquire)
    }
}

/// Writes each of `records` to `out`, and clears `stuck` after each.
fn write_records(mut out: impl Write, records: &Receiver<Queued>, stuck: &AtomicBool) {
    for Queued { record, done } in records {
        let _ = out.write_all(&record);
        stuck.store(false, Ordering::Release);
        let _ = done.send(());
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    #[test]
    fn a_stuck_output_delays_one_record_and_takes_the_queued_ones_later() {
        let (mut reader, writer) = io::pipe().expect("create a pipe");
        let fallback = Fallback::start(writer).expect("start the fallback");
        let more_than_a_pipe_holds = vec![b'.'; 1 << 20];
        fallback.write(&more_than_a_pipe_holds);
        let mut got = vec![0; more_than_a_pipe_holds.len() + QUEUE * b"queued".len()];
        reader.read_exact(&mut got[..1]).expect("the write began");
        for _ in 0..2 * QUEUE {
            let waited_for = fallback.enqueue(b"queued");
            assert!(waited_for.is_none(), "only the first record waits");
        }
        reader.read_exact(&mut got[1..]).expect("read the records");
        assert!(got.ends_with(b"queued"));
        fallback.write(b"after");
        drop(fallback);
        let mut rest = String::new();
        reader.read_to_string(&mut rest).expect("read the rest");
        assert_eq!(rest, "after", "what did not fit in the queue is dropped");
    }
}
