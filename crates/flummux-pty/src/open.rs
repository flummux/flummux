//! Allocating a PTY pair.

use std::os::fd::OwnedFd;

use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;

use crate::PtySize;

/// A freshly allocated PTY: the non-blocking master and the blocking slave.
pub(crate) struct PtyPair {
    pub(crate) master: OwnedFd,
    pub(crate) slave: OwnedFd,
}

/// Opens a PTY pair whose descriptors are all close-on-exec from creation, so
/// a child spawned concurrently on another thread never inherits them.
pub(crate) fn open(size: PtySize) -> Result<PtyPair, Errno> {
    // This is what `rustix::pty::openpt` does on Linux. On macOS `openpt` goes
    // through `posix_openpt`, which cannot set `O_CLOEXEC`, and setting it
    // afterwards would leave a window for another thread's fork to inherit it.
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
    let flags = rustix::fs::fcntl_getfl(&master)?;
    rustix::fs::fcntl_setfl(&master, flags | OFlags::NONBLOCK)?;
    Ok(PtyPair { master, slave })
}
