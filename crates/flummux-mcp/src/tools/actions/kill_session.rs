//! `kill-session`: closes a session.

use super::params::SessionTarget;
use crate::tools::Hints;
use flummux_protocol::AgentRequest;

target_tool!(
    KillSession,
    "kill-session",
    SessionTarget,
    "Closes a flummux session and every pane in it. Kind session.kill: allowed when this agent \
        created every pane in the session, denied otherwise by default. A missing target is the \
        session holding the pane this agent runs in, and this agent did not create that pane, \
        so by default it is refused there: name a session whose panes this agent created.",
    hints: Hints::DESTROYS,
    |target, _params| Ok(AgentRequest::KillSession { session: target })
);
