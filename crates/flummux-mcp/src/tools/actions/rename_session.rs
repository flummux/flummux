//! `rename-session`: gives a session a new name.

use crate::tools::Hints;
use flummux_protocol::AgentRequest;
use rmcp::schemars::JsonSchema;
use serde::Deserialize;

/// Which session, and its new name.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {
    /// The session, by its id, like "$0". Defaults to the session that holds
    /// the pane this agent runs in.
    target: Option<String>,
    /// The new name: 1 to 64 bytes, with no control, bidirectional or
    /// zero-width character. A name that breaks the rules is refused.
    name: String,
}

target_params!(Params => Session);

target_tool!(
    RenameSession,
    "rename-session",
    Params,
    "Renames a flummux session. Kind session.rename: allowed when this agent created every pane \
        in the session, denied otherwise by default. A missing target is the session holding \
        the pane this agent runs in, and this agent did not create that pane, so by default it \
        is refused there: name a session whose panes this agent created.",
    hints: Hints::SETS,
    |target, params| {
        Ok(AgentRequest::RenameSession {
            session: target,
            name: params.name,
        })
    }
);
