//! Pane starts: the reply to a request that created a pane, owed until the
//! pane's process has started or failed to start. Command-line clients,
//! `new -d` and agents wait for one.

use flummux_protocol::{AgentReply, ServerMessage};

use super::{Awaiting, End, Ticket};
use crate::command::Requester;
use crate::format::Format;
use crate::model::{ClientId, PaneId, SessionId};
use crate::state::State;

/// The reply a client is owed once a pane's start settles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StartReply {
    /// `CommandResult`, for a command line that created the pane.
    CommandResult,
    /// `SessionCreated` with this name, for `new -d`, whose session's first
    /// pane it is.
    SessionCreated {
        /// The session's id.
        session: SessionId,
        /// The session's name.
        name: String,
        /// The format of the line to print, expanded for the pane once its
        /// process has started, if one was asked for.
        print: Option<Format>,
    },
    /// `AgentReply` to the agent's request: `reply` once the pane has
    /// started, or the error.
    Agent {
        /// What the agent is told once the pane has started.
        reply: AgentReply,
    },
}

/// A reply owed once `pane`'s start settles.
#[derive(Debug)]
pub(crate) struct Start {
    /// The pane whose start the reply waits for.
    pane: PaneId,
    /// What its requester is told once the pane has started.
    reply: StartReply,
}

impl Start {
    /// A start an agent waits for: `reply` once `pane` has started.
    pub(crate) fn agent(pane: PaneId, reply: AgentReply) -> Box<dyn Awaiting> {
        Box::new(Start {
            pane,
            reply: StartReply::Agent { reply },
        })
    }

    /// Answers `ticket` with `result`: `Ok` once the pane's process started,
    /// `Err` with why it did not.
    fn answer(self, state: &mut State, ticket: Ticket, result: Result<(), String>) {
        match self.reply {
            StartReply::CommandResult => {
                let result = result.map(|()| String::new());
                state.report(Some(Requester::Cli(ticket.client)), result);
            }
            StartReply::SessionCreated {
                session,
                name,
                print,
            } => {
                let msg = match result {
                    Ok(()) => state.describe_created(session, self.pane, name, print.as_ref()),
                    Err(message) => ServerMessage::Error { message },
                };
                state.send_to(ticket.client, msg);
            }
            StartReply::Agent { reply } => {
                state.reply_to_agent(ticket, result.map(|()| reply));
            }
        }
    }
}

impl Awaiting for Start {
    fn pane(&self) -> Option<PaneId> {
        Some(self.pane)
    }

    fn end(self: Box<Self>, state: &mut State, ticket: Ticket, why: End) {
        let why = match why {
            End::Gone => return,
            End::PaneClosed(pane) => format!("{pane} was closed before its process started"),
            other => other.to_string(),
        };
        self.answer(state, ticket, Err(why));
    }
}

impl State {
    /// What `new -d` is told of `session`, named `name`, whose first pane,
    /// `pane`, has started: `SessionCreated` with the line `print` makes of
    /// the pane, or an `Error` that says the session was created when no line
    /// can be made, as when the pane has left the session: the line would
    /// describe another one.
    fn describe_created(
        &self,
        session: SessionId,
        pane: PaneId,
        name: String,
        print: Option<&Format>,
    ) -> ServerMessage {
        let line = |format| match self.locate(pane) {
            Some(loc) if loc.session != session => {
                Err(format!("{pane} left it before its process started"))
            }
            _ => self.pane_line(pane, format).map_err(|err| err.to_string()),
        };
        match print.map(line).transpose() {
            Ok(line) => ServerMessage::SessionCreated {
                name,
                output: line.unwrap_or_default(),
            },
            Err(err) => ServerMessage::Error {
                message: format!("session {name} was created, but not printed: {err}"),
            },
        }
    }

    /// Records that `client`, a command line or `new -d`, is owed `reply`
    /// once `pane`'s start settles.
    pub(crate) fn owe_start_reply(&mut self, pane: PaneId, client: ClientId, reply: StartReply) {
        let ticket = self.pending.server_ticket(client);
        self.pending.hold(ticket, Box::new(Start { pane, reply }));
    }

    /// Answers the request owed a reply for `pane`'s start, if any: `Ok` once
    /// its process started, `Err` with why it did not.
    pub(in crate::state) fn answer_start(&mut self, pane: PaneId, result: Result<(), String>) {
        if let Some((ticket, start)) = self.pending.take_first(|start: &Start| start.pane == pane) {
            start.answer(self, ticket, result);
        }
    }
}
