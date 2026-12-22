//! `display-message`: shows a message on the clients of a session.

use flummux_protocol::AgentRequest;
use rmcp::schemars::JsonSchema;
use serde::Deserialize;

/// Which session, and what to show.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {
    /// The session, by its id, like "$0". Defaults to the session that holds
    /// the pane this agent runs in.
    target: Option<String>,
    /// The message, at most 1024 bytes.
    text: String,
}

target_params!(Params => Session);

target_tool!(
    DisplayMessage,
    "display-message",
    Params,
    "Shows a message to every client attached to a flummux session: on the status bar's \
        row (the bottom row when the bar is off), or in a box over the panes when it is too \
        long for the row. It is an error if none is attached. Kind client.message: denied by \
        default, since text on a person's screen could pass for flummux's own; the person's \
        [agents] policy must allow it.",
    |target, params| {
        Ok(AgentRequest::DisplayMessage {
            session: target,
            text: params.text,
        })
    }
);
