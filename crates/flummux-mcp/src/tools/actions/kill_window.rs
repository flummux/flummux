//! `kill-window`: closes a window.

use super::params::WindowTarget;
use crate::tools::Hints;
use flummux_protocol::AgentRequest;

target_tool!(
    KillWindow,
    "kill-window",
    WindowTarget,
    "Closes a flummux window and every pane in it. The session closes with its last window. \
        Kind window.kill: allowed when this agent created every pane in the window, denied \
        otherwise by default. A missing target is the window holding the pane this agent runs \
        in, and this agent did not create that pane, so by default it is refused there: name a \
        window whose panes this agent created.",
    hints: Hints::DESTROYS,
    |target, _params| Ok(AgentRequest::KillWindow { window: target })
);
