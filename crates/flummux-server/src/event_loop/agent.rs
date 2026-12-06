//! How the state task answers agents: the hello that makes a connection one,
//! and the typed requests it sends after. Each request runs as a [`Command`]
//! through [`State::dispatch`], as the agent, and gets exactly one reply
//! carrying its id, now or once the pane it created has started or failed to
//! start.

use flummux_protocol::{AgentReply, AgentRequest, ServerMessage, SplitAxis};

use crate::command::{Actor, Axis, Command, CommandError, Outcome};
use crate::model::{ClientId, PaneId};
use crate::state::{StartReply, State};

/// The reply to a request from a connection that has not said hello.
const NOT_AN_AGENT: &str = "not an agent: send AgentHello first";
/// What an agent is told when it sends a request meant for a person.
pub(super) const AGENT_ONLY: &str = "an agent connection sends only agent requests";

impl State {
    /// Makes `client` an agent started in `origin_pane` by an MCP client
    /// called `name`, and says which agent it is, or why it cannot be one.
    pub(super) fn agent_hello(
        &mut self,
        client: ClientId,
        origin_pane: Option<u32>,
        name: Option<String>,
    ) -> ServerMessage {
        match self.register_agent(client, origin_pane, name) {
            Ok(agent) => ServerMessage::AgentWelcome { agent: agent.0 },
            Err(err) => ServerMessage::Error {
                message: err.to_string(),
            },
        }
    }

    /// Runs request `id` from `client` as its agent and answers it: at once
    /// when it fails, else as its outcome says.
    pub(super) fn agent_request(&mut self, client: ClientId, id: u64, request: AgentRequest) {
        let Some(
            actor @ Actor::Agent {
                id: agent,
                origin_pane,
            },
        ) = self.agent_actor(client)
        else {
            self.send_agent_reply(client, id, Err(NOT_AN_AGENT.to_owned()));
            return;
        };
        let cmd = command(request, origin_pane).inspect_err(|err| {
            let label = self.agent_label(agent);
            tracing::debug!(%agent, label, id, %err, "agent request not run");
        });
        match cmd
            .and_then(|cmd| self.dispatch(&actor, cmd))
            .map(|outcome| reply(&outcome))
        {
            Ok(Some(Reply::WhenStarted { pane, reply })) => {
                self.owe_start_reply(pane, client, StartReply::Agent { id, reply });
            }
            Ok(None) => {
                tracing::warn!(%agent, id, "no reply for the outcome of an agent request");
                let why = "internal error: no reply for this request".to_owned();
                self.send_agent_reply(client, id, Err(why));
            }
            Err(err) => self.send_agent_reply(client, id, Err(err.to_string())),
        }
    }
}

/// The command `request` stands for, for an agent whose origin pane is
/// `origin`.
fn command(request: AgentRequest, origin: Option<PaneId>) -> Result<Command, CommandError> {
    match request {
        AgentRequest::SplitPane {
            pane,
            axis,
            command,
            cwd,
            focus,
        } => Ok(Command::SplitPane {
            pane: target_pane(pane, origin)?,
            axis: match axis {
                SplitAxis::LeftRight => Axis::LeftRight,
                SplitAxis::TopBottom => Axis::TopBottom,
            },
            command,
            cwd,
            focus,
        }),
    }
}

/// The pane a request names, or the agent's origin pane for `None`.
fn target_pane(pane: Option<u32>, origin: Option<PaneId>) -> Result<PaneId, CommandError> {
    pane.map(PaneId)
        .or(origin)
        .ok_or(CommandError::NoOriginPane)
}

/// When an agent hears how its command went.
enum Reply {
    /// Once `pane`'s process has started, or with why it did not.
    WhenStarted {
        /// The pane whose start the reply waits for.
        pane: PaneId,
        /// What the agent is told once it has started.
        reply: AgentReply,
    },
}

/// The reply `outcome` makes, or `None` for an outcome with no arm here.
/// No agent request should produce such an outcome; if one does,
/// `agent_request` logs a warning and answers the agent with an
/// "internal error" reply.
fn reply(outcome: &Outcome) -> Option<Reply> {
    match *outcome {
        Outcome::PaneCreated { pane } => Some(Reply::WhenStarted {
            pane,
            reply: AgentReply::PaneCreated { pane: pane.0 },
        }),
        _ => None,
    }
}
