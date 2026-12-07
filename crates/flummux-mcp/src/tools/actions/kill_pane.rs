//! `kill-pane`: closes a pane.

use super::params::PaneTarget;
use crate::tools::Hints;
use flummux_protocol::AgentRequest;

target_tool!(
    KillPane,
    "kill-pane",
    PaneTarget,
    "Closes a flummux pane. Its window closes with its last pane, and the session with its last \
        window. Kind pane.kill: allowed on panes this agent created, denied on others by \
        default. A missing target is the pane this agent runs in, which this agent did not \
        create, so by default it is refused there: name a pane this agent created.",
    hints: Hints::DESTROYS,
    |target, _params| Ok(AgentRequest::KillPane { pane: target })
);
