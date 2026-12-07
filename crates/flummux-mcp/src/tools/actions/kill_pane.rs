//! `kill-pane`: closes a pane.

use super::params::PaneTarget;
use flummux_protocol::AgentRequest;

target_tool!(
    KillPane,
    "kill-pane",
    PaneTarget,
    "Closes a flummux pane. Its window closes with its last pane, and the session with its last \
        window. Kind pane.kill: allowed on panes this agent created, denied on others by default.",
    |target, _params| Ok(AgentRequest::KillPane { pane: target })
);
