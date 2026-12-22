//! Starting the child on the slave side of a PTY.
//!
//! This module holds three of the workspace's four `unsafe` blocks (the fourth
//! is in `foreground`). One registers a
//! `pre_exec` hook, needed because only such a hook can run `setsid` and
//! `TIOCSCTTY` in the child between `fork` and `exec`, and std's own `setsid`
//! is unstable. The second resets signals in the child through `libc`, since
//! neither std nor rustix can set a disposition safely. The third registers
//! the master with tokio's reactor, because tokio's checked constructor is
//! deprecated in favour of an `unsafe` one.
#![expect(
    unsafe_code,
    reason = "pre_exec is the only way to make the child a session leader with the PTY as its controlling terminal, and tokio's non-deprecated AsyncFd registration is an unsafe fn, and only libc can reset a signal's disposition or mask"
)]

use std::ffi::c_int;
use std::io;
use std::mem::MaybeUninit;
use std::ops::RangeInclusive;
use std::os::fd::OwnedFd;
use std::process::Stdio;
use std::ptr;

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
    if let Some(arg0) = &cmd.arg0 {
        command.arg0(arg0);
    }
    command.envs(cmd.env.iter().map(|(key, value)| (key, value)));
    if let Some(cwd) = &cmd.cwd {
        command.current_dir(cwd).env("PWD", cwd);
    }
    // SAFETY: the hook runs in the child between fork and exec, where only
    // async-signal-safe operations are sound. `prepare_child` calls `setsid`,
    // `ioctl(TIOCSCTTY)`, `signal`, `sigemptyset` and `sigprocmask`, all
    // async-signal-safe, and builds its errors with `from_raw_os_error` or
    // `last_os_error`: it does not allocate, take locks, log or touch any
    // state shared with the parent's other threads.
    unsafe {
        command.pre_exec(prepare_child);
    }
    // `command` owns the slave's copies, so dropping it at the end of this
    // function closes the parent's side of the slave.
    command.spawn().map_err(PtyError::Spawn)
}

/// Runs in the child before `exec`: makes it a session leader, then resets
/// its signals.
fn prepare_child() -> io::Result<()> {
    become_session_leader()?;
    reset_signals()
}

/// Makes the child a new session's leader with its stdin, already the PTY
/// slave (std redirects stdio before running `pre_exec` hooks), as the
/// session's controlling terminal.
fn become_session_leader() -> io::Result<()> {
    rustix::process::setsid()?;
    rustix::process::ioctl_tiocsctty(rustix::stdio::stdin())?;
    Ok(())
}

/// The standard signals: 1 to 31 on both macOS and Linux. Linux's
/// real-time signals above them are left alone, as tmux leaves them.
const STANDARD_SIGNALS: RangeInclusive<c_int> = 1..=31;

/// Gives every catchable standard signal its default disposition and then
/// unblocks every signal, so that a pane does not inherit what the server
/// inherited from whoever started it: a script's background job, for one,
/// ignores `SIGINT` and `SIGQUIT`.
fn reset_signals() -> io::Result<()> {
    let mut unblocked = MaybeUninit::<libc::sigset_t>::uninit();
    // SAFETY: `SIG_DFL` installs no handler, so no code can run as a result
    // of these calls; each signal number is valid and catchable on macOS and
    // Linux; `sigemptyset` initialises `unblocked` before `sigprocmask` reads
    // it, and `sigprocmask` writes no old set.
    let failed = unsafe {
        STANDARD_SIGNALS
            .filter(|&signal| signal != libc::SIGKILL && signal != libc::SIGSTOP)
            .any(|signal| libc::signal(signal, libc::SIG_DFL) == libc::SIG_ERR)
            || libc::sigemptyset(unblocked.as_mut_ptr()) != 0
            || libc::sigprocmask(libc::SIG_SETMASK, unblocked.as_ptr(), ptr::null_mut()) != 0
    };
    if failed {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
