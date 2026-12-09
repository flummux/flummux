//! `rotate-window`: moves every pane of a window one place along its order.

use flummux_protocol::AgentRequest;
use rmcp::schemars::JsonSchema;
use serde::Deserialize;

/// Which window, and which way its panes move.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {
    /// The window, by its id, like "@1". Defaults to the window that holds
    /// the pane this agent runs in.
    target: Option<String>,
    /// "up" moves every pane one place back in the window's order, the first
    /// to the last place; "down" one place on, the last to the first place.
    /// Defaults to "up".
    direction: Option<Rotation>,
}

/// Which way the panes of a window move.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "lowercase")]
enum Rotation {
    /// One place back; the first pane goes to the last place.
    Up,
    /// One place on; the last pane goes to the first place.
    Down,
}

target_params!(Params => Window);

target_tool!(
    RotateWindow,
    "rotate-window",
    Params,
    concat!(
        "Moves every pane of a flummux window one place along the window's order, like tmux \
            `rotate-window`: the rectangles stay, the panes change rectangles, and the window \
            is unzoomed. The pane that arrives in the active pane's place becomes the active \
            pane. Kind window.layout: allowed on windows whose every pane this agent created, \
            denied on others by default. It also changes the active pane, which needs \
            pane.focus, denied by default. ",
        missing_target!("window"),
    ),
    |target, params| {
        Ok(AgentRequest::RotateWindow {
            window: target,
            down: matches!(params.direction, Some(Rotation::Down)),
        })
    }
);
