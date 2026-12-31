//! Pseudoterminals for flummux panes.
//!
//! [`spawn()`] allocates a PTY, gives it the same terminal attributes on every
//! platform, starts a child on its slave side as a session leader with the PTY
//! as its controlling terminal, and returns the master as an async reader and
//! writer.
//!
//! This is the one workspace crate that does not forbid `unsafe_code`. Six
//! blocks in the `spawn` module need it: the `pre_exec` hook that makes the
//! child a session leader, resetting the child's signals in that hook,
//! registering the master with tokio's reactor, and three more in the hook
//! that keep descriptors this process inherited out of the child: marking one
//! close-on-exec, marking a range of them on Linux, and asking macOS how far
//! their numbers go. A seventh and an eighth, in the `foreground` module on
//! macOS alone, ask the kernel for a process's name, and for its directory or
//! its parent.
//! Everything else here uses safe `rustix` calls.

mod attrs;
mod foreground;
mod io;
mod open;
mod spawn;

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;

use rustix::io::Errno;
use rustix::termios::Winsize;
use tokio::process::Child;

pub use attrs::DISABLED;
pub use foreground::{ForegroundProbe, process_group_exists, process_parent};
pub use io::{PtyReader, PtyWriter};

/// The erase character (`VERASE`) every pane's terminal starts with: DEL, the
/// byte the Backspace key sends.
pub const ERASE: u8 = 0x7f;

/// A terminal size in character cells.
///
/// Zero is clamped to one when the size is applied, since a zero-sized
/// terminal confuses many programs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PtySize {
    /// Width in columns.
    pub cols: u16,
    /// Height in rows.
    pub rows: u16,
}

impl PtySize {
    fn to_winsize(self) -> Winsize {
        Winsize {
            ws_row: self.rows.max(1),
            ws_col: self.cols.max(1),
            ws_xpixel: 0,
            ws_ypixel: 0,
        }
    }
}

/// What to run inside a PTY.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PtyCommand {
    /// The program followed by its arguments. Must not be empty.
    pub argv: Vec<OsString>,
    /// The name the program sees as its own `argv[0]`, when `Some`. `argv[0]`
    /// is still the program that runs (looked up on `PATH` when it has no
    /// `/`); `None` gives the program `argv[0]` as its name.
    pub arg0: Option<OsString>,
    /// The child's working directory, which its `PWD` names as given here;
    /// the caller's, with `PWD` left alone, when `None`.
    pub cwd: Option<PathBuf>,
    /// Environment variables to set, applied after `clear_env`.
    pub env: Vec<(OsString, OsString)>,
    /// Inherited environment variables that the child does not get. One that
    /// `env` also names is set.
    pub unset: Vec<OsString>,
    /// Start from an empty environment instead of inheriting the caller's.
    pub clear_env: bool,
}

/// Failures to start or resize a PTY.
#[derive(Debug, thiserror::Error)]
pub enum PtyError {
    /// The command's `argv` was empty.
    #[error("the command to run is empty")]
    EmptyCommand,
    /// Allocating or configuring the PTY failed.
    #[error("cannot open a pseudoterminal")]
    Open(#[source] Errno),
    /// Starting the child failed.
    #[error("cannot start the command")]
    Spawn(#[source] std::io::Error),
    /// Setting the terminal size failed.
    #[error("cannot resize the pseudoterminal")]
    Resize(#[source] Errno),
}

/// The master side of a PTY whose child is running.
#[derive(Debug)]
pub struct Pty {
    master: io::Master,
}

impl Pty {
    /// A probe for the name and the working directory of the process in the
    /// PTY's foreground (see [`ForegroundProbe`]). Take it before
    /// [`Pty::split`]; it does not keep the master open.
    pub fn foreground(&self) -> ForegroundProbe {
        ForegroundProbe::new(&self.master)
    }

    /// Splits the master into a reader and a writer. The master closes, which
    /// hangs up the child, once both halves are dropped.
    pub fn split(self) -> (PtyReader, PtyWriter) {
        io::split(self.master)
    }
}

/// Runs `cmd` on a new PTY of the given size. The child's `argv[0]` is
/// `cmd.arg0` when set, else `argv[0]`.
///
/// The child is a session leader whose controlling terminal is the PTY, with
/// the slave as its stdin, stdout and stderr. No other descriptor of this
/// process reaches it, whether or not it is close-on-exec, such as one the
/// server inherited from the shell that started its client; the start fails
/// if they cannot be marked, which on Linux before 5.11 needs `/proc`. This
/// crate still opens its own descriptors close-on-exec from creation
/// (`open.rs`), because other children of this process do not go through the
/// hook that marks the rest. The child starts in cooked mode with the
/// attributes `attrs` sets: UTF-8-aware
/// erase, [`ERASE`] as the erase character, 38400 baud and no tab expansion.
/// It starts with every standard signal at its default disposition and none
/// blocked, whatever this process ignores or blocks.
///
/// # Errors
///
/// [`PtyError::EmptyCommand`] if `argv` is empty, [`PtyError::Open`] if the
/// PTY cannot be set up and [`PtyError::Spawn`] if the child cannot start.
///
/// # Panics
///
/// If called outside a tokio runtime.
pub fn spawn(cmd: &PtyCommand, size: PtySize) -> Result<(Pty, Child), PtyError> {
    // Checked before anything else so that a bad command allocates nothing.
    let program = cmd.argv.first().ok_or(PtyError::EmptyCommand)?;
    let pair = open::open(size).map_err(PtyError::Open)?;
    // Registering the master before spawning means a failure here cannot
    // leave a child running with nobody holding its terminal.
    let master = spawn::register(pair.master)
        .map_err(|err| PtyError::Open(Errno::from_io_error(&err).unwrap_or(Errno::IO)))?;
    let child = spawn::spawn_on(pair.slave, program, cmd)?;
    Ok((
        Pty {
            master: Arc::new(master),
        },
        child,
    ))
}

#[cfg(test)]
mod tests;
