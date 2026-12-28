//! What the kernel says about a process: the name and working directory of the
//! one in a PTY's foreground, and the parent of any.

#[cfg(target_os = "macos")]
use std::mem::offset_of;
use std::os::fd::OwnedFd;
use std::sync::{Arc, Weak};

use rustix::io::Errno;
use rustix::process::Pid;
use tokio::io::unix::AsyncFd;

use crate::io::Master;

/// Reads which process group is in the foreground of a PTY, and its leader's
/// name and working directory, as tmux's `#{pane_current_command}` and
/// `#{pane_current_path}` do. When either cannot be read, it reads the session
/// leader's. tmux does that for the directory on Linux only, and for the name
/// it gives the command the pane was started with, then its shell.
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

    /// The name of the foreground process group's leader. When it cannot be
    /// read, because the leader has exited while the rest of its pipeline runs
    /// (`git log | less`) or, on macOS, belongs to another user, it is that of
    /// the session's leader, the PTY's child. `None` when neither can be read
    /// or the terminal is closed.
    ///
    /// The name is the kernel's copy, cut to 15 bytes on Linux
    /// (`/proc/<pid>/comm`) and 31 on macOS (`proc_name(3)`), then converted
    /// to UTF-8 (a character the cut split becomes `\u{FFFD}`, which can make
    /// the string longer than the cut) and stripped of surrounding whitespace.
    pub fn command(&self) -> Option<String> {
        self.of_a_leader(process_name)
    }

    /// The working directory of the foreground process group's leader. When it
    /// cannot be read, because the leader belongs to another user or has exited
    /// while the rest of its pipeline runs (`git log | less`), it is that of
    /// the session's leader, the PTY's child. `None` when neither can be read
    /// or the terminal is closed.
    ///
    /// The path is the kernel's, so symbolic links are resolved, and invalid
    /// UTF-8 in it becomes `\u{FFFD}`. A deleted directory gives its old path,
    /// on Linux with ` (deleted)` after it. macOS cuts a path of 1,024 bytes
    /// or more at its start.
    ///
    /// On macOS the call can wait for the directory's file system, such as a
    /// network mount that does not answer.
    pub fn directory(&self) -> Option<String> {
        self.of_a_leader(process_directory)
    }

    /// The id of the foreground process group, or `None` when the terminal
    /// has none, is closed or it cannot be read. It is the id of the group's
    /// leader: the PTY's child leads its own group, so while it holds the
    /// foreground this is its pid.
    pub fn group(&self) -> Option<u32> {
        u32::try_from(self.leader()?.as_raw_nonzero().get()).ok()
    }

    /// What `read` gives for the pid of the foreground process group's leader
    /// or, when that is nothing, of the session's leader.
    fn of_a_leader(&self, read: fn(i32) -> Option<String>) -> Option<String> {
        let read = |leader: Pid| read(leader.as_raw_nonzero().get());
        self.leader()
            .and_then(read)
            .or_else(|| self.session_leader().and_then(read))
    }

    /// The foreground process group's id, which is its leader's pid.
    fn leader(&self) -> Option<Pid> {
        rustix::termios::tcgetpgrp(self.master.upgrade()?.get_ref()).ok()
    }

    /// The pid of the leader of the session the terminal controls: the PTY's
    /// child, a pane's shell.
    fn session_leader(&self) -> Option<Pid> {
        rustix::termios::tcgetsid(self.master.upgrade()?.get_ref()).ok()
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

/// The working directory of the process `pid`, or `None` when it cannot be
/// read.
fn process_directory(pid: i32) -> Option<String> {
    path_from(&directory_bytes(pid)?)
}

#[cfg(target_os = "linux")]
fn directory_bytes(pid: i32) -> Option<Vec<u8>> {
    use std::os::unix::ffi::OsStringExt;

    let path = std::fs::read_link(format!("/proc/{pid}/cwd")).ok()?;
    Some(path.into_os_string().into_vec())
}

#[cfg(target_os = "macos")]
fn directory_bytes(pid: i32) -> Option<Vec<u8>> {
    const LEN: usize = size_of::<libc::proc_vnodepathinfo>();
    const PATH: usize = offset_of!(libc::proc_vnodepathinfo, pvi_cdir.vip_path);
    const PATH_END: usize = offset_of!(libc::proc_vnodepathinfo, pvi_rdir);
    let info = pid_info::<LEN>(pid, libc::PROC_PIDVNODEPATHINFO)?;
    let path = info.get(PATH..PATH_END)?;
    path.split(|&byte| byte == 0).next().map(<[u8]>::to_vec)
}

/// What the kernel tells of the process `pid` for `flavor`, or `None` when it
/// tells nothing or not exactly `LEN` bytes, the size of the structure that
/// goes with the flavour.
#[cfg(target_os = "macos")]
#[expect(
    unsafe_code,
    reason = "proc_pidinfo is the only call that gives another process's directory or parent on macOS, and it is a C function"
)]
fn pid_info<const LEN: usize>(pid: i32, flavor: libc::c_int) -> Option<[u8; LEN]> {
    let mut buf = [0u8; LEN];
    let len = i32::try_from(LEN).ok()?;
    let info = buf.as_mut_ptr().cast();
    // SAFETY: the pointer and length describe `buf`, which is live and
    // writable for the whole call. Whatever the flavour, the kernel writes at
    // most `len` bytes and copies them as bytes, so `buf` needs no alignment,
    // and any bytes are valid in it.
    let written = unsafe { libc::proc_pidinfo(pid, flavor, 0, info, len) };
    (written == len).then_some(buf)
}

/// The pid of the parent of the process `pid`, or `None` when there is no
/// such process or its parent cannot be read. It never waits, and it works for
/// another user's process too, unless Linux hides those (`hidepid`).
pub fn process_parent(pid: u32) -> Option<u32> {
    parent_of(pid)
}

#[cfg(target_os = "linux")]
fn parent_of(pid: u32) -> Option<u32> {
    parent_in_stat(&std::fs::read(format!("/proc/{pid}/stat")).ok()?)
}

/// `PROC_PIDTBSDINFO` holds the parent too, but the kernel refuses it for
/// another user's process.
#[cfg(target_os = "macos")]
fn parent_of(pid: u32) -> Option<u32> {
    const LEN: usize = size_of::<libc::proc_bsdshortinfo>();
    const PARENT: usize = offset_of!(libc::proc_bsdshortinfo, pbsi_ppid);
    let info = pid_info::<LEN>(i32::try_from(pid).ok()?, libc::PROC_PIDT_SHORTBSDINFO)?;
    let parent = info.get(PARENT..)?.first_chunk()?;
    Some(u32::from_ne_bytes(*parent))
}

/// The parent's pid in the text of `/proc/<pid>/stat`: the second field after
/// the process's name, which stands in parentheses and may itself hold
/// parentheses and spaces.
#[cfg(any(target_os = "linux", test))]
fn parent_in_stat(stat: &[u8]) -> Option<u32> {
    let name_end = stat.iter().rposition(|&byte| byte == b')')?;
    let rest = std::str::from_utf8(stat.get(name_end + 1..)?).ok()?;
    rest.split_ascii_whitespace().nth(1)?.parse().ok()
}

/// The path in `bytes`, kept whole but for invalid UTF-8, which is replaced,
/// or `None` when it is empty.
fn path_from(bytes: &[u8]) -> Option<String> {
    (!bytes.is_empty()).then(|| String::from_utf8_lossy(bytes).into_owned())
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

    #[test]
    fn a_process_gives_its_directory_and_a_reaped_one_none() {
        let own = rustix::process::getpid().as_raw_nonzero().get();
        let current = std::env::current_dir().expect("a directory");
        assert_eq!(process_directory(own).as_deref(), current.to_str());
        let mut child = std::process::Command::new("true")
            .spawn()
            .expect("spawns true");
        let pid = i32::try_from(child.id()).expect("a pid");
        child.wait().expect("reaped");
        assert_eq!(process_directory(pid), None);
    }

    #[test]
    fn a_process_gives_its_parent_and_a_reaped_one_none() {
        let mut child = std::process::Command::new("cat")
            .stdin(std::process::Stdio::piped())
            .spawn()
            .expect("spawns cat");
        let pid = child.id();
        assert_eq!(process_parent(pid), Some(std::process::id()));
        drop(child.stdin.take());
        child.wait().expect("reaped");
        assert_eq!(process_parent(pid), None);
    }

    #[test]
    fn another_users_process_gives_its_parent() {
        assert_eq!(process_parent(1), Some(0));
    }

    #[test]
    fn the_parent_is_read_after_the_last_parenthesis() {
        assert_eq!(parent_in_stat(b"42 (cat) S 7 42 42 0"), Some(7));
        assert_eq!(parent_in_stat(b"42 (a) S 9 (\xff) R 7 42"), Some(7));
        assert_eq!(parent_in_stat(b"42 (cat) S"), None);
        assert_eq!(parent_in_stat(b""), None);
    }

    #[test]
    fn a_path_is_kept_whole_with_invalid_utf8_replaced() {
        assert_eq!(path_from(b"/ a b \n").as_deref(), Some("/ a b \n"));
        assert_eq!(path_from(b"/a\xffb").as_deref(), Some("/a\u{FFFD}b"));
        assert_eq!(path_from(b""), None);
    }
}
