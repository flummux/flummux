//! `resize-pane`: moves a pane's border.

use super::params::Towards;
use flummux_protocol::{AgentRequest, PaneDirection};
use rmcp::schemars::JsonSchema;
use serde::Deserialize;

/// Which pane, and which way its border moves.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {
    /// The pane, by its id, like "%3". Defaults to the pane this agent runs
    /// in.
    target: Option<String>,
    /// The way the border moves: "up", "down", "left" or "right".
    #[serde(with = "Towards")]
    #[schemars(with = "Towards")]
    direction: PaneDirection,
    /// How far, in cells, from 0 to 65535. The result is kept within the
    /// layout. Defaults to 1.
    cells: Option<u16>,
}

target_params!(Params => Pane);

target_tool!(
    ResizePane,
    "resize-pane",
    Params,
    "Moves a flummux pane's border by some cells, like tmux `resize-pane -U`, `-D`, `-L` or \
        `-R`. Kind pane.resize: allowed on panes this agent created, denied on others by \
        default. A missing target is the pane this agent runs in, which this agent did not \
        create, so by default it is refused there: name a pane this agent created.",
    |target, params| {
        Ok(AgentRequest::ResizePane {
            pane: target,
            direction: params.direction,
            cells: params.cells.unwrap_or(1),
        })
    }
);
