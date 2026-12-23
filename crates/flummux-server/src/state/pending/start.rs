//! Pane starts: a reply owed until a pane's process has started or failed to
//! start. Command-line clients that created the pane, `new -d`, `new -A -d`
//! that found a session still starting, and agents wait for one, which is
//! sent to them. Several can wait for one start. `new -P` without `-d` waits
//! for one too: the line shown on the client it attached.

use flummux_protocol::{AgentReply, ServerMessage};

use super::{Awaiting, End, Ticket};
use crate::command::{Actor, Command, CommandError, DisplayText, MessageOverrides, Requester};
use crate::format::Format;
use crate::model::{ClientId, PaneId, SessionId};
use crate::state::State;

/// The reply a client is owed once a pane's start settles: a message sent to
/// it, or a line shown on its screen.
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
    /// `SessionCreated`, for `new -A -d` that found a session whose first
    /// pane was still starting: the session as it is once that pane has
    /// started, or an error if it is gone by then or no line can be made. If
    /// the pane does not start, the error is the one `new -d` gets.
    SessionFound {
        /// The session's id.
        session: SessionId,
        /// The session's name when it was found.
        name: String,
        /// The format of the line to send with it, expanded for the active
        /// pane once the first pane's process has started, if one was asked
        /// for.
        print: Option<Format>,
    },
    /// The line of `new -P`, shown on the client if it is attached to the
    /// session it created, whose first pane it is. Nothing is shown when the
    /// pane does not start.
    SessionShown {
        /// The session's id.
        session: SessionId,
        /// The session's name when it was created.
        name: String,
        /// The format of the line, expanded for the pane once its process
        /// has started.
        print: Format,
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
    /// What its requester is told or shown once the pane has started.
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
            StartReply::SessionFound {
                session,
                name,
                print,
            } => {
                let found = result.and_then(|()| {
                    state
                        .describe_found(session, name, print.as_ref())
                        .map_err(|err| err.to_string())
                });
                let msg = found.unwrap_or_else(|message| ServerMessage::Error { message });
                state.send_to(ticket.client, msg);
            }
            StartReply::SessionShown {
                session,
                name,
                print,
            } => {
                if result.is_ok() {
                    state.show_created(ticket.client, session, self.pane, &name, print);
                }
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
        let line = |format| {
            self.check_not_moved(pane, session)?;
            self.pane_line(pane, format).map_err(|err| err.to_string())
        };
        match print.map(line).transpose() {
            Ok(line) => ServerMessage::SessionCreated {
                name,
                output: line.unwrap_or_default(),
            },
            Err(err) => ServerMessage::Error {
                message: not_printed(&name, &err),
            },
        }
    }

    /// The `SessionCreated` for `session`, which `new -A -d` found under
    /// `name`: its name now, and the line `print` makes of its active
    /// window's active pane.
    ///
    /// # Errors
    ///
    /// [`CommandError::SessionNotFound`] if the session is gone,
    /// [`CommandError::WindowNotFound`] if it has no active window, and the
    /// errors of [`State::pane_line`].
    pub(crate) fn describe_found(
        &self,
        session: SessionId,
        name: String,
        print: Option<&Format>,
    ) -> Result<ServerMessage, CommandError> {
        let Some(session) = self.sessions.get(&session) else {
            return Err(CommandError::SessionNotFound(name));
        };
        let output = match print {
            Some(format) => {
                let window = session
                    .active_window()
                    .ok_or(CommandError::WindowNotFound(session.active))?;
                self.pane_line(window.active, format)?
            }
            None => String::new(),
        };
        Ok(ServerMessage::SessionCreated {
            name: session.name.clone(),
            output,
        })
    }

    /// Shows `client` the line `print` makes of `pane`, the first pane of
    /// `session`, which `client` created as `name` and whose process has
    /// started. A client no longer attached to `session` is shown nothing.
    /// When no line can be made, as when the pane has left the session, why
    /// is shown instead.
    fn show_created(
        &mut self,
        client: ClientId,
        session: SessionId,
        pane: PaneId,
        name: &str,
        print: Format,
    ) {
        if self.focus(client).is_none_or(|at| at.session != session) {
            return;
        }
        if let Err(why) = self.check_not_moved(pane, session) {
            let why = not_printed(name, &why);
            self.report(Some(Requester::Attached(client)), Err(why));
            return;
        }
        let text = DisplayText::format(print, pane);
        let shown = self.dispatch(
            &Actor::Human { client },
            Command::DisplayMessage {
                client,
                text,
                overrides: MessageOverrides::default(),
            },
        );
        if let Err(err) = shown {
            self.show_failed_key(client, &err);
        }
    }

    /// Checks that `pane`, the first pane of `session`, has not moved to
    /// another session, which a line made of it would describe.
    ///
    /// # Errors
    ///
    /// That the pane left the session, if it is in another one.
    fn check_not_moved(&self, pane: PaneId, session: SessionId) -> Result<(), String> {
        match self.locate(pane) {
            Some(loc) if loc.session != session => {
                Err(format!("{pane} left it before its process started"))
            }
            _ => Ok(()),
        }
    }

    /// Records that `client`, a command line, `new -d`, `new -A -d` or
    /// `new -P`, is owed `reply` once `pane`'s start settles.
    pub(crate) fn owe_start_reply(&mut self, pane: PaneId, client: ClientId, reply: StartReply) {
        let ticket = self.pending.server_ticket(client);
        self.pending.hold(ticket, Box::new(Start { pane, reply }));
    }

    /// Answers every request owed a reply for `pane`'s start, in the order
    /// they arrived: `Ok` once its process started, `Err` with why it did
    /// not.
    pub(in crate::state) fn answer_start(&mut self, pane: PaneId, result: &Result<(), String>) {
        for (ticket, start) in self.pending.take_each(|start: &Start| start.pane == pane) {
            start.answer(self, ticket, result.clone());
        }
    }
}

/// The error that the session `name` was created, but that no line of it can
/// be made, because of `why`.
fn not_printed(name: &str, why: &str) -> String {
    format!("session {name} was created, but not printed: {why}")
}
