//! Starting the child on the slave side of a PTY.
//!
//! This module holds six of the workspace's eight `unsafe` blocks (the other
//! two are in `foreground`). One registers a
//! `pre_exec` hook, needed because only such a hook can run `setsid` and
//! `TIOCSCTTY` in the child between `fork` and `exec`, and std's own `setsid`
//! is unstable. The second resets signals in the child through `libc`, since
//! neither std nor rustix can set a disposition safely. The third registers
//! the master with tokio's reactor, because tokio's checked constructor is
//! deprecated in favour of an `unsafe` one. The other three keep descriptors
//! the server inherited out of the child, also through `libc`: `fcntl` marks
//! one close-on-exec, which rustix does only for a number proven to be open;
//! `close_range` marks all of them in one call on Linux, and `proc_pidinfo`
//! tells how far their numbers go on macOS, and std offers neither.
#![expect(
    unsafe_code,
    reason = "pre_exec is the only way to make the child a session leader with the PTY as its controlling terminal, and tokio's non-deprecated AsyncFd registration is an unsafe fn, and only libc can reset a signal's disposition or mask, or mark descriptors that this process does not own and tell how far their numbers go"
)]

use std::ffi::c_int;
use std::io;
use std::mem::MaybeUninit;
use std::ops::RangeInclusive;
use std::os::fd::OwnedFd;
use std::process::Stdio;
use std::ptr;

#[cfg(target_os = "linux")]
use rustix::fs::{Mode, OFlags, RawDir};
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
    for name in &cmd.unset {
        command.env_remove(name);
    }
    command.envs(cmd.env.iter().map(|(key, value)| (key, value)));
    if let Some(cwd) = &cmd.cwd {
        command.current_dir(cwd).env("PWD", cwd);
    }
    // SAFETY: the hook runs in the child between fork and exec, where only
    // async-signal-safe operations are sound. `prepare_child` calls `setsid`,
    // `ioctl(TIOCSCTTY)`, `signal`, `sigemptyset`, `sigprocmask` and `fcntl`,
    // and, as bare system calls, `close_range` on Linux and `proc_pidinfo` on
    // macOS, all async-signal-safe. Where Linux lacks `close_range` it lists
    // `/proc/self/fd` with `open`, `getdents64` and `close`, also bare system
    // calls, into a buffer on the stack, and parses the names in place. It
    // builds its errors from raw OS error codes or with `last_os_error`: it
    // does not allocate, take locks, log or touch any state shared with the
    // parent's other threads.
    unsafe {
        command.pre_exec(prepare_child);
    }
    // `command` owns the slave's copies, so dropping it at the end of this
    // function closes the parent's side of the slave.
    command.spawn().map_err(PtyError::Spawn)
}

/// Runs in the child before `exec`: makes it a session leader, resets its
/// signals, then leaves it no descriptors but its terminal.
fn prepare_child() -> io::Result<()> {
    become_session_leader()?;
    reset_signals()?;
    close_inherited_on_exec()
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

/// The first descriptor a pane must not inherit: those below it are its
/// terminal.
const FIRST_INHERITED: c_int = libc::STDERR_FILENO + 1;

/// Has the kernel close every descriptor but the pane's terminal when its
/// program starts.
///
/// They are marked, not closed here, because std reports a failed `exec` to
/// the parent through one of them.
#[cfg(target_os = "macos")]
fn close_inherited_on_exec() -> io::Result<()> {
    (FIRST_INHERITED..descriptor_bound()?).for_each(set_close_on_exec);
    Ok(())
}

/// Has the kernel close every descriptor but the pane's terminal when its
/// program starts.
///
/// They are marked, not closed here, because std reports a failed `exec` to
/// the parent through one of them.
///
/// When neither way of marking them works, the first error is the one kept:
/// the listing's own "No such file or directory" would read as a missing
/// program.
#[cfg(target_os = "linux")]
fn close_inherited_on_exec() -> io::Result<()> {
    mark_range().or_else(|unsupported| mark_listed().map_err(|_| unsupported))
}

/// A number above every descriptor open in this process.
///
/// It comes from the size of the descriptor table, because the soft limit
/// does not bound descriptors opened before it was lowered.
#[cfg(target_os = "macos")]
fn descriptor_bound() -> io::Result<c_int> {
    // SAFETY: with a null buffer of size 0 the call writes nothing and returns
    // the bytes a full listing needs. It is a bare system call that takes no
    // lock and allocates nothing.
    let bytes =
        unsafe { libc::proc_pidinfo(libc::getpid(), libc::PROC_PIDLISTFDS, 0, ptr::null_mut(), 0) };
    match usize::try_from(bytes) {
        Ok(bytes) if bytes > 0 => c_int::try_from(bytes / size_of::<libc::proc_fdinfo>())
            .map_err(|_| io::Error::from_raw_os_error(libc::EOVERFLOW)),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Marks `fd` close-on-exec. A number that is not open is left alone, which
/// is the call's only failure here.
fn set_close_on_exec(fd: c_int) {
    // SAFETY: the call touches no memory of the process, and POSIX lists
    // `fcntl` as async-signal-safe.
    unsafe {
        libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
    }
}

/// Marks every descriptor from [`FIRST_INHERITED`] up close-on-exec in one
/// call, which Linux has from 5.11.
#[cfg(target_os = "linux")]
fn mark_range() -> io::Result<()> {
    // SAFETY: the kernel takes three `unsigned int`s. The flag is one, and the
    // two descriptor numbers are non-negative `int`s, which have the same width
    // and the same bits. With this flag the call closes nothing, so no
    // descriptor in use is invalidated.
    let result = unsafe {
        libc::syscall(
            libc::SYS_close_range,
            FIRST_INHERITED,
            c_int::MAX,
            libc::CLOSE_RANGE_CLOEXEC,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Marks every descriptor from [`FIRST_INHERITED`] up close-on-exec, one by
/// one as `/proc` lists them, for kernels without `close_range`.
#[cfg(target_os = "linux")]
pub(crate) fn mark_listed() -> io::Result<()> {
    let directory = rustix::fs::open(
        c"/proc/self/fd",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let mut buffer = [MaybeUninit::<u8>::uninit(); 1024];
    let mut entries = RawDir::new(directory, &mut buffer);
    while let Some(entry) = entries.next() {
        let entry = entry?;
        let number = entry.file_name().to_str().ok().map(str::parse::<c_int>);
        if let Some(Ok(fd)) = number
            && fd >= FIRST_INHERITED
        {
            set_close_on_exec(fd);
        }
    }
    Ok(())
}
