//! Replies owed to clients until the start of the pane their request created
//! settles, as `source-file` replies once its file is read: command-line
//! clients, `new -d` and agents.

use flummux_protocol::{AgentReply, ServerMessage};

use super::State;
use crate::command::Requester;
use crate::model::{ClientId, PaneId};

/// The reply a client is owed once a pane's start settles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StartReply {
    /// `CommandResult`, for a command line that created the pane.
    CommandResult,
    /// `SessionCreated` with this name, for `new -d`, whose session's first
    /// pane it is.
    SessionCreated {
        /// The session's name.
        name: String,
    },
    /// `AgentReply` to request `id`: `reply` once the pane has started, or
    /// the error.
    Agent {
        /// The request's id.
        id: u64,
        /// What the agent is told once the pane has started.
        reply: AgentReply,
    },
}

/// One client owed a reply for one pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct OwedReply {
    /// Who is owed it.
    client: ClientId,
    /// What it is owed.
    reply: StartReply,
}

impl State {
    /// Records that `client` is owed `reply` once `pane`'s start settles.
    pub(crate) fn owe_start_reply(&mut self, pane: PaneId, client: ClientId, reply: StartReply) {
        self.owed_replies.insert(pane, OwedReply { client, reply });
    }

    /// Answers the client owed a reply for `pane`, if any: `Ok` once its
    /// process started, `Err` with why it did not.
    pub(super) fn answer_start(&mut self, pane: PaneId, result: Result<(), String>) {
        let Some(OwedReply { client, reply }) = self.owed_replies.remove(&pane) else {
            return;
        };
        match reply {
            StartReply::CommandResult => {
                let result = result.map(|()| String::new());
                self.report(Some(Requester::Cli(client)), result);
            }
            StartReply::SessionCreated { name } => {
                let msg = match result {
                    Ok(()) => ServerMessage::SessionCreated { name },
                    Err(message) => ServerMessage::Error { message },
                };
                self.send_to(client, msg);
            }
            StartReply::Agent { id, reply } => {
                self.send_agent_reply(client, id, result.map(|()| reply));
            }
        }
    }

    /// Answers, in pane order, every client owed a reply for a pane that
    /// was closed before its process started.
    pub(super) fn answer_closed_starts(&mut self) {
        if self.owed_replies.is_empty() {
            return;
        }
        let closed: Vec<PaneId> = self
            .owed_replies
            .keys()
            .copied()
            .filter(|&pane| self.locate(pane).is_none())
            .collect();
        for pane in closed {
            let why = format!("{pane} was closed before its process started");
            self.answer_start(pane, Err(why));
        }
    }

    /// Drops every reply owed to `client`, which has gone.
    pub(super) fn forget_replies_to(&mut self, client: ClientId) {
        self.owed_replies.retain(|_, owed| owed.client != client);
    }
}
