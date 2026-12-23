//! Naming the process in a PTY's foreground.

use std::os::fd::OwnedFd;
use std::sync::{Arc, Weak};

use rustix::io::Errno;
use rustix::process::Pid;
use tokio::io::unix::AsyncFd;

use crate::io::Master;

/// Reads which process group is in the foreground of a PTY, and its name,
/// as tmux's `#{pane_current_command}` does.
///
/// It does not keep the PTY's master open: once the master is closed it finds
/// no foreground group.
#[derive(Debug)]
pub struct ForegroundProbe {
    master: Weak<AsyncFd<OwnedFd>>,
}

impl ForegroundProbe {
    pub(crate) fn new(master: &Master) -> Self {
        Self {
            master: Arc::downgrade(master),
        }
    }

    /// The name of the foreground process group's leader, or `None` when the
    /// terminal has no foreground group or is closed, the process is gone or
    /// its name cannot be read.
    ///
    /// The name is the kernel's copy, cut to 15 bytes on Linux
    /// (`/proc/<pid>/comm`) and 31 on macOS (`proc_name(3)`), then converted
    /// to UTF-8 (a character the cut split becomes `\u{FFFD}`, which can make
    /// the string longer than the cut) and stripped of surrounding whitespace.
    pub fn command(&self) -> Option<String> {
        process_name(self.leader()?.as_raw_nonzero().get())
    }

    /// The id of the foreground process group, or `None` when the terminal
    /// has none, is closed or it cannot be read. It is the id of the group's
    /// leader: the PTY's child leads its own group, so while it holds the
    /// foreground this is its pid.
    pub fn group(&self) -> Option<u32> {
        u32::try_from(self.leader()?.as_raw_nonzero().get()).ok()
    }

    /// The foreground process group's id, which is its leader's pid.
    fn leader(&self) -> Option<Pid> {
        rustix::termios::tcgetpgrp(self.master.upgrade()?.get_ref()).ok()
    }
}

/// Whether the process group `group` still has a process in it, as
/// `kill(-group, 0)` says, which sends no signal: only "no such process"
/// means it is gone, so a group whose processes this process may not signal
/// still exists. A stopped job's group exists,
/// and so does one whose last process has exited until its parent reaps it.
pub fn process_group_exists(group: u32) -> bool {
    let Some(pid) = i32::try_from(group).ok().and_then(Pid::from_raw) else {
        return false;
    };
    rustix::process::test_kill_process_group(pid) != Err(Errno::SRCH)
}

#[cfg(target_os = "linux")]
fn process_name(pid: i32) -> Option<String> {
    let comm = std::fs::read(format!("/proc/{pid}/comm")).ok()?;
    name_from(&comm)
}

#[cfg(target_os = "macos")]
#[expect(
    unsafe_code,
    reason = "proc_name(3) is the only call that names an arbitrary pid on macOS, and it is a C function"
)]
fn process_name(pid: i32) -> Option<String> {
    const NAME_LEN: usize = 2 * libc::MAXCOMLEN;
    let mut buf = [0u8; NAME_LEN + 1];
    let len = u32::try_from(NAME_LEN).ok()?;
    // SAFETY: the pointer and length describe `buf`, which is live and
    // writable for the whole call. `proc_name` writes at most `NAME_LEN`
    // bytes, and the one extra byte stays zero, so the `strlen` it uses to
    // compute its return value stops inside `buf`.
    let written = unsafe { libc::proc_name(pid, buf.as_mut_ptr().cast(), len) };
    let written = usize::try_from(written).ok().filter(|&n| n > 0)?;
    name_from(buf.get(..written)?)
}

/// The name in `bytes`, with surrounding whitespace trimmed and invalid UTF-8
/// replaced, or `None` when it is empty.
fn name_from(bytes: &[u8]) -> Option<String> {
    let name = String::from_utf8_lossy(bytes);
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::CommandExt;

    use super::*;

    #[test]
    fn a_living_group_exists_and_a_reaped_one_does_not() {
        let own = rustix::process::getpgrp().as_raw_nonzero().get();
        assert!(process_group_exists(u32::try_from(own).expect("positive")));
        let mut child = std::process::Command::new("true")
            .process_group(0)
            .spawn()
            .expect("spawns true");
        let group = child.id();
        child.wait().expect("reaped");
        assert!(!process_group_exists(group));
        assert!(!process_group_exists(0));
    }
}
