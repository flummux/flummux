//! `break-pane`: moves a pane into a window of its own.

use crate::tools::ReplyKind;
use flummux_protocol::AgentRequest;
use rmcp::schemars::JsonSchema;
use serde::Deserialize;

/// Which pane, and whether the window it ends up in is selected.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {
    /// The pane, by its id, like "%3". Defaults to the pane this agent runs
    /// in.
    target: Option<String>,
    /// Whether the pane's window becomes the session's active window. Defaults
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
    concat!(
        "Moves a flummux pane into a new window of its own. A window's only pane takes its \
            window along instead: the window keeps its id and name and gets a free index, and \
            if it was the one shown, another may be shown instead unless `focus`. Returns the \
            window and the pane, like {\"window\": \"@4\", \"pane\": \"%6\"}. Kind pane.break: \
            allowed on panes this agent created, denied on others by default; focusing that \
            window also needs window.focus. ",
        missing_target!(pane),
    ),
    reply: ReplyKind::WindowCreated,
    |target, params| {
        Ok(AgentRequest::BreakPane {
            pane: target,
            focus: params.focus,
        })
    }
);
