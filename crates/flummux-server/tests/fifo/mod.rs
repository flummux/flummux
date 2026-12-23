//! A FIFO a test pane holds open, and a watcher that reports once every
//! writer has closed it.
//!
//! Shared by the crate's unit tests (through a `#[path]` module) and its
//! integration tests.

use std::io::{self, Read};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::thread;

use tokio::net::unix::pipe;
use tokio::sync::oneshot;

/// Makes a FIFO named `held` in `dir` and returns its path.
pub(crate) fn fifo(dir: &Path) -> PathBuf {
    let path = dir.join("held");
    let made = std::process::Command::new("mkfifo")
        .arg(&path)
        .status()
        .expect("run mkfifo");
    assert!(made.success(), "mkfifo failed");
    path
}

/// Opens the reading end of the FIFO at `path`, for [`closed`], without
/// waiting for a writer.
pub(crate) fn reading_end(path: &Path) -> OwnedFd {
    pipe::OpenOptions::new()
        .open_receiver(path)
        .expect("open the FIFO")
        .into_blocking_fd()
        .expect("make the FIFO blocking")
}

/// Reads `held` to end of file on a detached thread, reporting how many bytes
/// it read once every writer has closed it.
///
/// kqueue never reports end of file on a FIFO, so tokio's pipe cannot wait
/// for it on macOS. A failing test abandons the thread instead of waiting for
/// it. Call it only once a writer holds the FIFO: a read with no writer open
/// ends at once, and the reader going away would block the writer's open.
pub(crate) fn closed(held: OwnedFd) -> oneshot::Receiver<io::Result<usize>> {
    let (tx, rx) = oneshot::channel();
    thread::spawn(move || {
        let mut rest = Vec::new();
        let _ = tx.send(std::fs::File::from(held).read_to_end(&mut rest));
    });
    rx
}
