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
        option is on, since it can end with its last client. Success does not mean the session \
        ended: it stays when whoever turned the option on may no longer kill it without asking, \
        so list sessions to check.",
    hints: Hints::DESTROYS,
    |target, _params| Ok(AgentRequest::DetachClient { session: target })
);
