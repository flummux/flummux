//! The commands of the action requests that create a pane and need more than
//! a target worked out: a new window and a new session.

use std::path::PathBuf;

use flummux_protocol::Size;

use crate::command::Command;
use crate::model::SessionId;
use crate::start_dir::StartDir;

/// The command that opens a window in `session` at its lowest free index,
/// starting `command` in `cwd`, which becomes its active window if `focus`.
pub(super) fn window(
    session: SessionId,
    command: Option<Vec<String>>,
    cwd: Option<PathBuf>,
    focus: bool,
) -> Command {
    Command::NewWindow {
        session,
        index: None,
        command,
        cwd,
        focus,
    }
}

/// The command that starts session `name` detached, at `size`, running
/// `command` in `cwd`, or in the home directory when `None`.
pub(super) fn new_session(
    name: Option<String>,
    command: Option<Vec<String>>,
    cwd: Option<PathBuf>,
    size: Size,
) -> Command {
    Command::NewSession {
        name,
        command,
        cwd: StartDir::new(cwd, None),
        size,
    }
}
