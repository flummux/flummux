//! Starting the child on the slave side of a PTY.
//!
//! This module holds the workspace's single `unsafe` block. It is needed
//! because only a `pre_exec` hook can run `setsid` and `TIOCSCTTY` in the
//! child between `fork` and `exec`, and std's own `setsid` is unstable.
#![expect(
    unsafe_code,
    reason = "pre_exec is the only way to make the child a session leader with the PTY as its controlling terminal"
)]

use std::io;
use std::os::fd::OwnedFd;
use std::process::Stdio;

use tokio::process::{Child, Command};

use crate::{PtyCommand, PtyError};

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
