//! Async read and write halves of a PTY master.

use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, ready};

use rustix::io::Errno;
use tokio::io::unix::AsyncFd;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use crate::{PtyError, PtySize};

/// The PTY master registered with the tokio reactor, shared by both halves.
pub(crate) type Master = Arc<AsyncFd<OwnedFd>>;

/// The readable half of a PTY master: the child's output.
///
/// Reaches EOF once every slave descriptor is closed, which normally means the
/// child and anything it started have exited.
#[derive(Debug)]
pub struct PtyReader {
    master: Master,
}

/// The writable half of a PTY master: the child's input, plus resizing.
#[derive(Debug)]
pub struct PtyWriter {
    master: Master,
}

/// Splits a master into its two halves. The descriptor closes, hanging up the
/// child, once both halves are dropped.
pub(crate) fn split(master: Master) -> (PtyReader, PtyWriter) {
    let reader = PtyReader {
        master: Arc::clone(&master),
    };
    (reader, PtyWriter { master })
}

impl PtyWriter {
    /// Changes the terminal size the child sees. The kernel sends `SIGWINCH`
    /// to the child's foreground process group.
    ///
    /// # Errors
    ///
    /// [`PtyError::Resize`] if the size cannot be set on the master.
    pub fn resize(&self, size: PtySize) -> Result<(), PtyError> {
        rustix::termios::tcsetwinsize(self.master.get_ref(), size.to_winsize())
            .map_err(PtyError::Resize)
    }
}

/// Which readiness a non-blocking operation waits for.
#[derive(Clone, Copy)]
enum Direction {
    Read,
    Write,
}

/// Runs a non-blocking syscall on the master once the reactor reports it
/// ready, retrying whenever readiness turns out to be stale.
fn poll_master<T>(
    master: &AsyncFd<OwnedFd>,
    cx: &mut Context<'_>,
    direction: Direction,
    mut op: impl FnMut(BorrowedFd<'_>) -> rustix::io::Result<T>,
) -> Poll<io::Result<T>> {
    loop {
        let mut guard = ready!(match direction {
            Direction::Read => master.poll_read_ready(cx),
            Direction::Write => master.poll_write_ready(cx),
        })?;
        // `EAGAIN` converts to `WouldBlock`, which makes `try_io` clear the
        // stale readiness and hand back `Err`, so we wait again.
        if let Ok(result) = guard.try_io(|fd| op(fd.as_fd()).map_err(io::Error::from)) {
            return Poll::Ready(result);
        }
    }
}

impl AsyncRead for PtyReader {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let unfilled = buf.initialize_unfilled();
        let read = ready!(poll_master(&self.master, cx, Direction::Read, |fd| {
            match rustix::io::read(fd, &mut *unfilled) {
                // Linux reports a hung-up slave as `EIO` rather than EOF.
                Err(Errno::IO) => Ok(0),
                other => other,
            }
        }))?;
        buf.advance(read);
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for PtyWriter {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        poll_master(&self.master, cx, Direction::Write, |fd| {
            rustix::io::write(fd, buf)
        })
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        // Writes go straight to the kernel; there is no userspace buffer.
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        // A PTY cannot be half-closed: closing the master hangs up the child,
        // which happens when both halves are dropped.
        Poll::Ready(Ok(()))
    }
}
