//! `new-window`: opens a window in a session.

use super::params::check_spawn;
use crate::tools::{Hints, ReplyKind};
use flummux_protocol::AgentRequest;
use rmcp::schemars::JsonSchema;
use serde::Deserialize;
use std::path::PathBuf;

/// Where the window opens, and what it runs.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {
    /// The session to open the window in, by its id, like "$0". Defaults to
    /// the session that holds the pane this agent runs in.
    target: Option<String>,
    /// The program to run in the window's pane and its arguments, like
    /// `["vim", "notes.txt"]`. It is run directly, not through a shell, as the
    /// user who owns the flummux server, and must not be empty. Defaults to
    /// the default command (`default-command`, or the default shell when that
    /// is empty).
    command: Option<Vec<String>>,
    /// The absolute path of the directory the pane starts in. Defaults to the
    /// session's working directory.
    cwd: Option<PathBuf>,
    /// Whether the new window becomes the session's active window. Defaults
    /// to false, unlike the command line's `new-window`, which selects it.
    /// Focusing is refused unless the person's `[agents]` policy allows
    /// `window.focus`.
    #[serde(default)]
    focus: bool,
}

target_params!(Params => Session);

target_tool!(
    NewWindow,
    "new-window",
    Params,
    "Opens a new window in a flummux session and starts a command \
        in it. Returns the new ids, like {\"window\": \"@4\", \"pane\": \"%6\"}. Kind \
        window.new: allowed by default; focusing the window also needs window.focus.",
    reply: ReplyKind::WindowCreated,
    hints: Hints::DESTROYS,
    |target, params| {
        let (command, cwd) = check_spawn(params.command, params.cwd)?;
        Ok(AgentRequest::NewWindow {
            session: target,
            command,
            cwd,
            focus: params.focus,
        })
    }
);
