//! `detach-client`: detaches the clients of a session.

use super::params::SessionTarget;
use crate::tools::Hints;
use flummux_protocol::AgentRequest;

target_tool!(
    DetachClient,
    "detach-client",
    SessionTarget,
    "Detaches every client attached to a flummux session, like tmux `detach-client -s`. It is an \
        error if none is attached. Kind client.detach: denied by default; the person's [agents] \
        policy must allow it. Also judged as session.kill when the session's destroy-unattached \
        option is on, since it ends with its last client.",
    hints: Hints::DESTROYS,
    |target, _params| Ok(AgentRequest::DetachClient { session: target })
);
