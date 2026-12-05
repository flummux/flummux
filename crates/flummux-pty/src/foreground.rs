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
    ///
    /// The name is the kernel's copy, cut to 15 bytes on Linux
    /// (`/proc/<pid>/comm`) and 31 on macOS (`proc_name(3)`), then converted
    /// to UTF-8 (a character the cut split becomes `\u{FFFD}`, which can make
    /// the string longer than the cut) and stripped of surrounding whitespace.
    pub fn command(&self) -> Option<String> {
        let group = rustix::termios::tcgetpgrp(self.master.get_ref()).ok()?;
        process_name(group.as_raw_nonzero().get())
    }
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
