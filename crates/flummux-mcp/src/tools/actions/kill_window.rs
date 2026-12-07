//! `kill-window`: closes a window.

use super::params::WindowTarget;
use flummux_protocol::AgentRequest;

target_tool!(
    KillWindow,
    "kill-window",
    WindowTarget,
    "Closes a flummux window and every pane in it. The session closes with its last window. Kind \
        window.kill: allowed when this agent created every pane in the window, denied otherwise \
        by default.",
    |target, _params| Ok(AgentRequest::KillWindow { window: target })
);
