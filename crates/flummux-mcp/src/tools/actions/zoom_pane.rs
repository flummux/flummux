//! `zoom-pane`: toggles the zoom of a window's active pane.

use super::params::WindowTarget;
use flummux_protocol::AgentRequest;

target_tool!(
    ZoomPane,
    "zoom-pane",
    WindowTarget,
    "Toggles the zoom of a flummux window's active pane, like tmux `resize-pane -Z`. Kind \
        pane.zoom: judged by the panes the zoom hides or reveals, so allowed when this agent \
        created every pane it hides (zooming in) or the zoomed pane (zooming out), denied \
        otherwise by default. A missing target is the window holding the pane this agent runs \
        in, and this agent did not create that pane, so by default it is refused there: name a \
        window whose panes this agent created.",
    |target, _params| Ok(AgentRequest::ZoomPane { window: target })
);
