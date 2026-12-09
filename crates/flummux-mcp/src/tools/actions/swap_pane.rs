//! `swap-pane`: exchanges the places of two panes of a window.

use crate::tools::IdKind;
use flummux_protocol::{AgentRequest, SwapWith};
use rmcp::schemars::JsonSchema;
use serde::Deserialize;

/// Which two panes, and whether the target becomes the active pane.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {
    /// The pane that takes the other's place, by its id, like "%3". Defaults
    /// to the pane this agent runs in.
    target: Option<String>,
    /// The pane it changes places with, in the same window: its id, like
    /// "%4", or "next" or "previous" for the pane after or before the target
    /// in the window's order, wrapping.
    with: String,
    /// Whether the target becomes the window's active pane. Defaults to
    /// false, unlike the command line's `swap-pane`, which does that unless
    /// given `-d`. Focusing is refused unless the person's `[agents]` policy
    /// allows `pane.focus`.
    #[serde(default)]
    focus: bool,
}

/// The pane `with` names.
fn partner(with: &str) -> Result<SwapWith, crate::tools::InvalidParams> {
    Ok(match with {
        "next" => SwapWith::Next,
        "previous" => SwapWith::Previous,
        id => SwapWith::Pane(IdKind::Pane.read(id)?),
    })
}

target_params!(Params => Pane);

target_tool!(
    SwapPane,
    "swap-pane",
    Params,
    concat!(
        "Exchanges the places of two panes of one flummux window, like tmux `swap-pane`: each \
            takes the other's rectangle and place in the window's order, and the window is \
            unzoomed. Kind pane.swap: allowed when this agent created both panes, denied \
            otherwise by default; focus also needs pane.focus, and unzooming a pane this agent \
            did not create needs pane.zoom. ",
        missing_target!(pane),
    ),
    |target, params| {
        Ok(AgentRequest::SwapPane {
            pane: target,
            with: partner(&params.with)?,
            focus: params.focus,
        })
    }
);
