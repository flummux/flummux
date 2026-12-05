//! Allocating a PTY pair.

use std::os::fd::{AsFd, OwnedFd};

use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;

use crate::{PtySize, attrs};

/// A freshly allocated PTY: the non-blocking master and the blocking slave.
pub(crate) struct PtyPair {
    pub(crate) master: OwnedFd,
    pub(crate) slave: OwnedFd,
}

/// Opens a PTY pair whose descriptors are all close-on-exec from creation, so
/// a child spawned concurrently on another thread never inherits them. The
/// slave gets its size and its terminal attributes before anyone can use it.
pub(crate) fn open(size: PtySize) -> Result<PtyPair, Errno> {
    let master = rustix::fs::open(
        "/dev/ptmx",
        OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    // No fork happens here: `grantpt` is a no-op on Linux and an ioctl on
    // macOS, so tokio's `SIGCHLD` handler does not affect it.
    rustix::pty::grantpt(&master)?;
    rustix::pty::unlockpt(&master)?;
    let name = rustix::pty::ptsname(&master, Vec::new())?;
    let slave = rustix::fs::open(
        name.as_c_str(),
        OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    rustix::termios::tcsetwinsize(&slave, size.to_winsize())?;
    attrs::apply(slave.as_fd())?;
    let flags = rustix::fs::fcntl_getfl(&master)?;
    rustix::fs::fcntl_setfl(&master, flags | OFlags::NONBLOCK)?;
    Ok(PtyPair { master, slave })
}
