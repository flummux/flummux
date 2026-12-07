//! `kill-session`: closes a session.

use super::params::SessionTarget;
use flummux_protocol::AgentRequest;

target_tool!(
    KillSession,
    "kill-session",
    SessionTarget,
    "Closes a flummux session and every pane in it. Kind session.kill: allowed when this agent \
        created every pane in the session, denied otherwise by default.",
    |target, _params| Ok(AgentRequest::KillSession { session: target })
);
