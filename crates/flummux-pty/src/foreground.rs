//! Naming the process in a PTY's foreground.

use crate::io::Master;

/// Reads the name of the process group that is in the foreground of a PTY,
/// as tmux's `#{pane_current_command}` does.
#[derive(Debug)]
pub struct ForegroundProbe {
    master: Master,
}

impl ForegroundProbe {
    pub(crate) fn new(master: Master) -> Self {
        Self { master }
    }

    /// The name of the foreground process group's leader, or `None` when the
    /// terminal has no foreground group, the process is gone or its name
    /// cannot be read.
    pub fn command(&self) -> Option<String> {
        let group = rustix::termios::tcgetpgrp(self.master.get_ref()).ok()?;
        process_name(group.as_raw_nonzero().get())
    }
}

#[cfg(target_os = "linux")]
fn process_name(pid: i32) -> Option<String> {
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    non_empty(comm.trim())
}

#[cfg(target_os = "macos")]
#[expect(
    unsafe_code,
    reason = "proc_name(3) is the only call that names an arbitrary pid on macOS, and it is a C function"
)]
fn process_name(pid: i32) -> Option<String> {
    let mut buf = [0u8; 2 * libc::MAXCOMLEN];
    let len = u32::try_from(buf.len()).ok()?;
    // SAFETY: the pointer and length describe `buf`, which is live and
    // writable for the whole call.
    let written = unsafe { libc::proc_name(pid, buf.as_mut_ptr().cast(), len) };
    let written = usize::try_from(written).ok().filter(|&n| n > 0)?;
    non_empty(&String::from_utf8_lossy(buf.get(..written)?))
}

fn non_empty(name: &str) -> Option<String> {
    (!name.is_empty()).then(|| name.to_owned())
}
