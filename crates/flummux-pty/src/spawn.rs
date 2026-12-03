//! Starting the child on the slave side of a PTY.
//!
//! This module holds two of the workspace's three `unsafe` blocks (the third is
//! in `foreground`). One registers a
//! `pre_exec` hook, needed because only such a hook can run `setsid` and
//! `TIOCSCTTY` in the child between `fork` and `exec`, and std's own `setsid`
//! is unstable. The other registers the master with tokio's reactor, because
//! tokio's checked constructor is deprecated in favour of an `unsafe` one.
#![expect(
    unsafe_code,
    reason = "pre_exec is the only way to make the child a session leader with the PTY as its controlling terminal, and tokio's non-deprecated AsyncFd registration is an unsafe fn"
)]

use std::io;
use std::os::fd::OwnedFd;
use std::process::Stdio;

use tokio::io::unix::AsyncFd;
use tokio::process::{Child, Command};

use crate::{PtyCommand, PtyError};

/// Registers the master with the tokio reactor.
///
/// Must be called inside a tokio runtime, like `AsyncFd::register`.
pub(crate) fn register(master: OwnedFd) -> io::Result<AsyncFd<OwnedFd>> {
    // SAFETY: `register` requires the descriptor to stay open and unchanged
    // for the `AsyncFd`'s whole life, and `as_raw_fd` to keep returning it.
    // The `AsyncFd` owns the `OwnedFd`, which is never exposed mutably, never
    // converted back into a raw descriptor and never closed except by its
    // own drop together with the `AsyncFd`; `OwnedFd::as_raw_fd` always
    // returns the same descriptor, which is valid because `OwnedFd` owns it.
    unsafe { AsyncFd::register(master) }.map_err(io::Error::from)
}

/// Spawns `cmd` with `slave` as its stdin, stdout and stderr, as a session
/// leader whose controlling terminal is the slave.
///
/// Consumes `slave`: every parent-side copy of it is closed before this
/// returns, so the master sees EOF as soon as the child's side closes.
pub(crate) fn spawn_on(
    slave: OwnedFd,
    program: &std::ffi::OsStr,
    cmd: &PtyCommand,
) -> Result<Child, PtyError> {
    let stdin = slave.try_clone().map_err(PtyError::Spawn)?;
    let stdout = slave.try_clone().map_err(PtyError::Spawn)?;
    let mut command = Command::new(program);
    command
        .args(cmd.argv.iter().skip(1))
        .stdin(Stdio::from(stdin))
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(slave));
    if cmd.clear_env {
        command.env_clear();
    }
    command.envs(cmd.env.iter().map(|(key, value)| (key, value)));
    if let Some(cwd) = &cmd.cwd {
        command.current_dir(cwd);
    }
    // SAFETY: the hook runs in the child between fork and exec, where only
    // async-signal-safe operations are sound. `become_session_leader` makes
    // two raw syscalls and builds its error with `from_raw_os_error`: it does
    // not allocate, take locks, log or touch any state shared with the
    // parent's other threads.
    unsafe {
        command.pre_exec(become_session_leader);
    }
    // `command` owns the slave's copies, so dropping it at the end of this
    // function closes the parent's side of the slave.
    command.spawn().map_err(PtyError::Spawn)
}

/// Makes the child a new session's leader with its stdin, already the PTY
/// slave (std redirects stdio before running `pre_exec` hooks), as the
/// session's controlling terminal.
fn become_session_leader() -> io::Result<()> {
    rustix::process::setsid()?;
    rustix::process::ioctl_tiocsctty(rustix::stdio::stdin())?;
    Ok(())
}
