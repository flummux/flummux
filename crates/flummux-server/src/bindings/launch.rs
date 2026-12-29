//! The bindings that start a program in a pane, with the panes and
//! directories they name not yet resolved.

use super::{PaneRef, WindowRef};
use crate::command::Axis;
use crate::format::Format;

/// What a command line that starts a program in a pane asks for, before it
/// is resolved against the state (`State::launch_command`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LaunchBinding {
    /// Open a window at the place a `-t` target names, or in the current
    /// session.
    NewWindow {
        /// The place ([`WindowRef::place`]); the lowest free index of the
        /// current session when `None`.
        target: Option<WindowRef>,
        /// Whether the new window becomes its session's active window.
        focus: bool,
        /// Where its pane starts (`-c`), a format of the active pane of the
        /// session a target names, or else of the active pane; the session's
        /// directory when `None` or when it expands to nothing.
        cwd: Option<Format>,
        /// The command's words: none for the default command, one for a shell
        /// command line, more for a program and its arguments.
        words: Vec<String>,
    },
    /// Start a new process in the pane a `-t` target names, or the active
    /// pane.
    RespawnPane {
        /// The pane; the active one when `None`.
        target: Option<PaneRef>,
        /// Whether a process still running there is hung up first (`-k`).
        kill: bool,
        /// Where the process starts (`-c`), a format of the pane; the pane's
        /// last directory when `None` or when it expands to nothing.
        cwd: Option<Format>,
        /// The command's words: none for the pane's last command, one for a
        /// shell command line, more for a program and its arguments.
        words: Vec<String>,
    },
    /// Split the pane a `-t` target names, or the active pane.
    SplitPane {
        /// The pane; the active one when `None`.
        target: Option<PaneRef>,
        /// Whether the new pane goes right of or below it.
        axis: Axis,
        /// Whether the new pane becomes its window's active pane.
        focus: bool,
        /// Where the new pane starts (`-c`), a format of the pane split; the
        /// session's directory when `None` or when it expands to nothing.
        cwd: Option<Format>,
        /// The command's words: none for the default command, one for a shell
        /// command line, more for a program and its arguments.
        words: Vec<String>,
    },
}
