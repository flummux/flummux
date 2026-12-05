//! The host's signals, turned into events the attach loop selects on.

use crate::attached::AttachOutcome;
use crossterm::terminal::size as terminal_size;
use flummux_protocol::Size;
use std::io;
use tokio::signal::unix::{Signal, SignalKind, signal};
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;

/// Fallback when the host terminal cannot report its size.
const FALLBACK_SIZE: (u16, u16) = (80, 24);

/// The host terminal's size; a terminal that cannot be queried still gets a
/// usable attachment rather than a failure.
pub(crate) fn host_size() -> Size {
    let (cols, rows) = terminal_size().unwrap_or_else(|e| {
        tracing::warn!(error = %e, "cannot read the terminal size; assuming 80x24");
        FALLBACK_SIZE
    });
    Size::new(cols, rows)
}

/// What the host tells the attach loop apart from typed input.
pub(crate) struct HostEvents {
    /// The latest host terminal size; a burst of resizes leaves only the
    /// newest value.
    pub(crate) size: watch::Receiver<Size>,
    /// A stop request from SIGTERM or SIGHUP, with the outcome it ends in.
    pub(crate) stop: oneshot::Receiver<AttachOutcome>,
}

/// The registered host signal streams, not yet being watched.
pub(crate) struct HostSignals {
    window_change: Signal,
    terminate: Signal,
    hangup: Signal,
}

impl HostSignals {
    /// Registers the handlers. Must happen before the terminal goes raw.
    pub(crate) fn register() -> io::Result<Self> {
        Ok(Self {
            window_change: signal(SignalKind::window_change())?,
            terminate: signal(SignalKind::terminate())?,
            hangup: signal(SignalKind::hangup())?,
        })
    }

    /// Starts watching, with `initial` as the size already known. The task
    /// ends once it has sent a stop, when a resize finds the events dropped,
    /// or when every signal stream has ended.
    pub(crate) fn spawn(self, initial: Size) -> (HostEvents, JoinHandle<()>) {
        let (size_tx, size) = watch::channel(initial);
        let (stop_tx, stop) = oneshot::channel();
        let Self {
            mut window_change,
            mut terminate,
            mut hangup,
        } = self;
        let watcher = tokio::spawn(async move {
            let outcome = loop {
                tokio::select! {
                    Some(()) = window_change.recv() => {
                        if size_tx.send(host_size()).is_err() {
                            return;
                        }
                    }
                    Some(()) = terminate.recv() => break AttachOutcome::Terminated,
                    Some(()) = hangup.recv() => break AttachOutcome::LostTty,
                    else => return,
                }
            };
            // The attach loop may already be gone; nothing else to do.
            let _ = stop_tx.send(outcome);
        });
        (HostEvents { size, stop }, watcher)
    }
}

/// The outcome a stop request ends the attachment with. A watcher that ended
/// without sending one never ends it, so this then stays pending forever.
pub(crate) async fn stopped(stop: oneshot::Receiver<AttachOutcome>) -> AttachOutcome {
    match stop.await {
        Ok(outcome) => outcome,
        Err(_) => std::future::pending().await,
    }
}
