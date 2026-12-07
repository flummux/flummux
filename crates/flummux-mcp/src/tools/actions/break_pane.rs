//! `break-pane`: moves a pane into a window of its own.

use crate::tools::ReplyKind;
use flummux_protocol::AgentRequest;
use rmcp::schemars::JsonSchema;
use serde::Deserialize;

/// Which pane, and whether the new window is selected.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {
    /// The pane, by its id, like "%3". Defaults to the pane this agent runs
    /// in.
    target: Option<String>,
    /// Whether the new window becomes the session's active window. Defaults
    /// to false, unlike the command line's `break-pane`, which selects it.
    /// Focusing is refused unless the person's `[agents]` policy allows
    /// `window.focus`.
    #[serde(default)]
    focus: bool,
}

target_params!(Params => Pane);

target_tool!(
    BreakPane,
    "break-pane",
    Params,
    "Moves a flummux pane into a new window of its own. Returns the new window and the pane, \
        like {\"window\": \"@4\", \"pane\": \"%6\"}. Kind pane.break: allowed on panes this \
        agent created, denied on others by default; focusing the new window also needs \
        window.focus. A missing target is the pane this agent runs in, which this agent did not \
        create, so by default it is refused there: name a pane this agent created.",
    reply: ReplyKind::WindowCreated,
    |target, params| {
        Ok(AgentRequest::BreakPane {
            pane: target,
            focus: params.focus,
        })
    }
);
