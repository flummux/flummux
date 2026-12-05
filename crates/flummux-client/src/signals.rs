//! The host's signals, turned into events the attach loop selects on.

use crossterm::terminal::size as terminal_size;
use flummux_protocol::Size;
use std::io;
use tokio::signal::unix::{Signal, SignalKind, signal};
use tokio::sync::watch;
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
}

/// The registered host signal streams, not yet being watched.
pub(crate) struct HostSignals {
    window_change: Signal,
}

impl HostSignals {
    /// Registers the handlers. Must happen before the terminal goes raw.
    pub(crate) fn register() -> io::Result<Self> {
        Ok(Self {
            window_change: signal(SignalKind::window_change())?,
        })
    }

    /// Starts watching, with `initial` as the size already known. The task
    /// ends when the events are dropped or the signal stream ends.
    pub(crate) fn spawn(self, initial: Size) -> (HostEvents, JoinHandle<()>) {
        let (tx, size) = watch::channel(initial);
        let mut window_change = self.window_change;
        let watcher = tokio::spawn(async move {
            while window_change.recv().await.is_some() {
                if tx.send(host_size()).is_err() {
                    break;
                }
            }
        });
        (HostEvents { size }, watcher)
    }
}
