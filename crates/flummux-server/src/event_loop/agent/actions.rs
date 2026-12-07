//! The action requests an agent sends (issue #16): splitting, creating,
//! selecting, resizing, zooming, scrolling, breaking, killing and renaming
//! panes, windows and sessions, showing a message, detaching clients,
//! stopping the server and sourcing a file. Each maps to the [`Command`] it
//! stands for, and its outcome to the reply the agent gets.

use flummux_protocol::{AgentReply, AgentRequest, SplitAxis};

use super::{Reply, unmapped};
use crate::command::{Actor, Axis, Command, Outcome};
use crate::model::PaneId;
use crate::state::State;

/// The reply to `request`, an action from `actor`, whose origin pane is
/// `origin`.
pub(super) fn answer(
    state: &mut State,
    actor: &Actor,
    origin: Option<PaneId>,
    request: AgentRequest,
) -> Reply {
    match request {
        AgentRequest::SplitPane {
            pane,
            axis,
            command,
            cwd,
            focus,
        } => {
            let split = |pane| Command::SplitPane {
                pane,
                axis: split_axis(axis),
                command,
                cwd,
                focus,
            };
            let cmd = state.target(pane, origin, PaneId, |f| f.pane).map(split);
            state.run(actor, cmd, pane_created)
        }
        request => unmapped(state, actor, origin, request),
    }
}

/// The arrangement `axis` asks for.
fn split_axis(axis: SplitAxis) -> Axis {
    match axis {
        SplitAxis::LeftRight => Axis::LeftRight,
        SplitAxis::TopBottom => Axis::TopBottom,
    }
}

/// The reply to a command that creates a pane: sent once the pane has
/// started.
fn pane_created(_: &State, outcome: Outcome) -> Result<Reply, Outcome> {
    match outcome {
        Outcome::PaneCreated { pane } => Ok(Reply::WhenStarted {
            pane,
            reply: AgentReply::PaneCreated { pane: pane.0 },
        }),
        other => Err(other),
    }
}

#[cfg(test)]
mod tests {
    use flummux_protocol::KeyInput;

    use super::super::UNSUPPORTED;
    use super::*;
    use crate::model::AgentId;
    use crate::pty::INPUT_BACKLOG;
    use crate::testing::{fake_state, test_config};

    #[test]
    fn a_request_with_no_mapping_is_not_supported_yet() {
        let (mut state, spawned, _receivers, _clock) = fake_state(test_config(), INPUT_BACKLOG);
        let actor = Actor::Agent {
            id: AgentId(0),
            origin_pane: None,
        };
        let request = AgentRequest::SendKeys {
            pane: Some(0),
            keys: vec![KeyInput::Text("x".into())],
        };
        let reply = answer(&mut state, &actor, None, request);
        assert!(matches!(reply, Reply::Now(Err(err)) if err == UNSUPPORTED));
        assert!(spawned.lock().unwrap().is_empty(), "nothing was run");
    }
}
