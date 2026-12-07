//! `scroll-pane`: scrolls a pane's view through its history.

use flummux_protocol::AgentRequest;
use rmcp::schemars::JsonSchema;
use serde::Deserialize;

/// Which pane, and how far.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {
    /// The pane, by its id, like "%3". Defaults to the pane this agent runs
    /// in.
    target: Option<String>,
    /// How many lines to scroll: positive goes back into history, negative
    /// towards live output. Any value is taken and kept within the history.
    lines: i32,
}

target_params!(Params => Pane);

target_tool!(
    ScrollPane,
    "scroll-pane",
    Params,
    "Scrolls a flummux pane's view back into its history, or towards live output. It only moves \
        the view. Kind pane.scroll: allowed on panes this agent created, denied on others by \
        default. A missing target is the pane this agent runs in, which this agent did not \
        create, so by default it is refused there: name a pane this agent created.",
    |target, params| {
        Ok(AgentRequest::ScrollPane {
            pane: target,
            lines: params.lines,
        })
    }
);
