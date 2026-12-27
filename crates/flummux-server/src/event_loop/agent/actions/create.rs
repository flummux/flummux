//! The commands of the action requests that create a pane and need more than
//! a target worked out: a split and a new session.

use std::path::PathBuf;

use flummux_protocol::{Size, SplitAxis};

use crate::command::{Axis, Command};
use crate::model::PaneId;
use crate::start_dir::StartDir;

/// The command that splits `pane` along `axis`, starting `command` in `cwd`
/// in the new pane, which becomes the window's active pane if `focus`.
pub(super) fn split(
    pane: PaneId,
    axis: SplitAxis,
    command: Option<Vec<String>>,
    cwd: Option<PathBuf>,
    focus: bool,
) -> Command {
    Command::SplitPane {
        pane,
        axis: along(axis),
        command,
        cwd,
        focus,
    }
}

/// The axis `axis` names.
pub(super) fn along(axis: SplitAxis) -> Axis {
    match axis {
        SplitAxis::LeftRight => Axis::LeftRight,
        SplitAxis::TopBottom => Axis::TopBottom,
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
