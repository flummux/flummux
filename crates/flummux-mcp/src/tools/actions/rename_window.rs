//! `rename-window`: gives a window a new name.

use crate::tools::Hints;
use flummux_protocol::AgentRequest;
use rmcp::schemars::JsonSchema;
use serde::Deserialize;

/// Which window, and its new name.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {
    /// The window, by its id, like "@1". Defaults to the window that holds
    /// the pane this agent runs in.
    target: Option<String>,
    /// The new name: 1 to 64 bytes, with no control, bidirectional or
    /// zero-width character. A name that breaks the rules is refused.
    name: String,
}

target_params!(Params => Window);

target_tool!(
    RenameWindow,
    "rename-window",
    Params,
    "Renames a flummux window. Kind window.rename: allowed when this agent created every pane \
        in the window, denied otherwise by default. A missing target is the window holding the \
        pane this agent runs in, and this agent did not create that pane, so by default it is \
        refused there: name a window whose panes this agent created.",
    hints: Hints::SETS,
    |target, params| {
        Ok(AgentRequest::RenameWindow {
            window: target,
            name: params.name,
        })
    }
);
