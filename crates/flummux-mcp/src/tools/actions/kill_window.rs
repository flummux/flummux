//! `kill-window`: closes a window.

use super::params::WindowTarget;
use crate::tools::Hints;
use flummux_protocol::AgentRequest;

target_tool!(
    KillWindow,
    "kill-window",
    WindowTarget,
    concat!(
        "Closes a flummux window and every pane in it. The session closes with its last window. \
            Kind window.kill: allowed when this agent created every pane in the window, denied \
            otherwise by default. ",
        missing_target!("window"),
    ),
    hints: Hints::DESTROYS,
    |target, _params| Ok(AgentRequest::KillWindow { window: target })
);
