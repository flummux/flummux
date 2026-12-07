//! `detach-client`: detaches the clients of a session.

use super::params::SessionTarget;
use flummux_protocol::AgentRequest;

target_tool!(
    DetachClient,
    "detach-client",
    SessionTarget,
    "Detaches every client attached to a flummux session, like tmux `detach-client -s`. It is an \
        error if none is attached. Kind client.detach: denied by default; the person's [agents] \
        policy must allow it.",
    |target, _params| Ok(AgentRequest::DetachClient { session: target })
);
