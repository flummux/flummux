//! `new-session`: starts a detached session.

use super::params::check_spawn;
use crate::tools::{Hints, ReplyKind};
use flummux_protocol::AgentRequest;
use rmcp::schemars::JsonSchema;
use serde::Deserialize;
use std::path::PathBuf;

/// What the new session is called and runs.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {
    /// The session's name: 1 to 64 bytes, with no control, bidirectional or
    /// zero-width character. Defaults to a name the server picks.
    name: Option<String>,
    /// The program to run in the session's first pane and its arguments, like
    /// `["vim", "notes.txt"]`. It is run directly, not through a shell, as the
    /// user who owns the flummux server, and must not be empty. Defaults to
    /// the default command (`default-command`, or the default shell when that
    /// is empty).
    command: Option<Vec<String>>,
    /// The absolute path of the directory the pane starts in. It must exist.
    /// Defaults to the user's home directory.
    cwd: Option<PathBuf>,
}

params_tool!(
    NewSession,
    "new-session",
    Params,
    "Starts a new flummux session, detached, at the size the \
        `default-size` option sets (80 columns by 24 rows unless configured), like tmux \
        `new-session -d`. Returns the new ids, like {\"session\": \"$1\", \
        \"window\": \"@4\", \"pane\": \"%6\"}. Kind session.new: allowed by default.",
    reply: ReplyKind::SessionCreated,
    hints: Hints::DESTROYS,
    |params| {
        let (command, cwd) = check_spawn(params.command, params.cwd)?;
        Ok(AgentRequest::NewSession {
            name: params.name,
            command,
            cwd,
        })
    }
);
