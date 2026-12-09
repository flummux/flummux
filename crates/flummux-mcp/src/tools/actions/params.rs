//! What the action tools share: targets, direction, and the checks on
//! `command` and paths.

use crate::tools::InvalidParams;
use flummux_protocol::excerpt;
use flummux_protocol::{PaneDirection, SplitAxis};
use rmcp::schemars::JsonSchema;
use serde::Deserialize;
use std::path::{Path, PathBuf};

/// A tool that takes only a pane.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct PaneTarget {
    /// The pane, by its id, like "%3". Defaults to the pane this agent runs
    /// in.
    target: Option<String>,
}

/// A tool that takes only a window.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct WindowTarget {
    /// The window, by its id, like "@1". Defaults to the window that holds
    /// the pane this agent runs in.
    target: Option<String>,
}

/// A tool that takes only a session.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct SessionTarget {
    /// The session, by its id, like "$0". Defaults to the session that holds
    /// the pane this agent runs in.
    target: Option<String>,
}

target_params!(PaneTarget => Pane, WindowTarget => Window, SessionTarget => Session);

/// What a new pane runs and where, once checked.
pub(crate) type Spawn = (Option<Vec<String>>, Option<PathBuf>);

/// Checks the `command` and `cwd` of a new pane: the program is named, and
/// the directory is absolute.
pub(crate) fn check_spawn(
    command: Option<Vec<String>>,
    cwd: Option<PathBuf>,
) -> Result<Spawn, InvalidParams> {
    check_command(command.as_deref())?;
    check_absolute("cwd", cwd.as_deref())?;
    Ok((command, cwd))
}

/// Refuses a `command` with no program to run.
fn check_command(command: Option<&[String]>) -> Result<(), InvalidParams> {
    let no_program = command.is_some_and(|command| command.first().is_none_or(String::is_empty));
    if no_program {
        return Err(InvalidParams(
            "command is empty: name a program to run".to_owned(),
        ));
    }
    Ok(())
}

/// Refuses a path that is not absolute; `what` names the parameter.
pub(super) fn check_absolute(what: &str, path: Option<&Path>) -> Result<(), InvalidParams> {
    match path.filter(|path| !path.is_absolute()) {
        Some(path) => Err(InvalidParams(format!(
            "{what} {} is relative: give an absolute path",
            excerpt(&path.to_string_lossy())
        ))),
        None => Ok(()),
    }
}

/// A way a border moves, as the agent names it.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(remote = "PaneDirection", rename_all = "lowercase")]
pub(crate) enum Towards {
    /// Towards the top.
    Up,
    /// Towards the bottom.
    Down,
    /// Towards the left.
    Left,
    /// Towards the right.
    Right,
}

/// How two panes are arranged, as the agent names it.
#[derive(Default, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "lowercase")]
pub(crate) enum SplitDirection {
    /// Below the other pane.
    #[default]
    Vertical,
    /// To the right of the other pane.
    Horizontal,
}

impl SplitDirection {
    /// The axis this direction names.
    pub(crate) fn axis(self) -> SplitAxis {
        match self {
            SplitDirection::Vertical => SplitAxis::TopBottom,
            SplitDirection::Horizontal => SplitAxis::LeftRight,
        }
    }
}
