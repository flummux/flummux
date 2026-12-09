//! `join-pane`: moves a pane beside another, in its own window or another.

use super::params::SplitDirection;
use crate::tools::IdKind;
use flummux_protocol::AgentRequest;
use rmcp::schemars::JsonSchema;
use serde::Deserialize;

/// Which pane moves, which pane it goes beside and how.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {
    /// The pane to move, by its id, like "%3". Defaults to the pane this
    /// agent runs in.
    target: Option<String>,
    /// The pane to put it beside, by its id, like "%5". That pane is split and
    /// the moved pane takes the new half.
    beside: String,
    /// Where the moved pane goes: "vertical" puts it below the pane named by
    /// `beside` (tmux `join-pane -v`), "horizontal" to its right (tmux
    /// `join-pane -h`). Defaults to "vertical".
    #[serde(default)]
    direction: SplitDirection,
    /// Whether the moved pane becomes its window's active pane and that window
    /// its session's active window. Defaults to false, unlike the command
    /// line's `join-pane`, which focuses it. Focusing is refused unless the
    /// person's `[agents]` policy allows both `pane.focus` and `window.focus`.
    #[serde(default)]
    focus: bool,
}

target_params!(Params => Pane);

target_tool!(
    JoinPane,
    "join-pane",
    Params,
    concat!(
        "Moves a flummux pane beside another pane, in its own window or another, splitting that \
            pane, like tmux `join-pane` and `move-pane` (the inverse of break-pane). A window \
            left with no pane closes. Kind pane.join: allowed on panes this agent created, \
            denied on others by default; focusing the moved pane also needs pane.focus and \
            window.focus. ",
        missing_target!(pane),
    ),
    |target, params| {
        Ok(AgentRequest::JoinPane {
            pane: target,
            beside: IdKind::Pane.read(&params.beside)?,
            axis: params.direction.axis(),
            focus: params.focus,
        })
    }
);
