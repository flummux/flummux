//! How the state task answers each message: client requests become commands
//! run as the human. Agents' requests are mapped in `agent.rs`, and what a
//! person types in `state/events/input.rs`.

use flummux_protocol::{ClientMessage, HostTerminal, ServerMessage};

use super::agent::AGENT_ONLY;
use super::{Flow, StateMsg};
use crate::command::{Actor, Command, CommandError, Outcome};
use crate::model::ClientId;
use crate::outbox;
use crate::pty::PaneEvent;
use crate::state::State;

/// [`Flow::Removed`] when a session `ended`, else [`Flow::Continue`].
fn removed_if(ended: bool) -> Flow {
    if ended { Flow::Removed } else { Flow::Continue }
}

/// The actor a client's requests run as.
pub(super) fn human(client: ClientId) -> Actor {
    Actor::Human { client }
}

/// The reply a client gets for a successful command, if any: only creating
/// a session and attaching to one are answered.
pub(super) fn reply(outcome: Outcome) -> Option<ServerMessage> {
    match outcome {
        Outcome::SessionCreated { name, .. } => Some(ServerMessage::SessionCreated {
            name,
            output: String::new(),
        }),
        Outcome::Attached { name, .. } => Some(ServerMessage::Attached { name }),
        _ => None,
    }
}

impl State {
    /// Handles one message. Nothing a client or pane sends can make this
    /// fail: problems are replied to or logged. Every pending reply whose
    /// pane the message closed is then ended, whether a command closed it or
    /// its process exited or failed to start. Then, if no confirmation
    /// prompt is up, the next waiting is put up: an answer, a timeout, a
    /// cancel or a client going is followed by the next prompt once the
    /// message is done, never from inside the ending. So is the next question
    /// an agent asks, if the client now used most recently shows none. Last,
    /// the state shown of each agent is worked out from all of that.
    ///
    /// [`Flow::Stop`] once the state is stopping, whatever stopped it: a
    /// signal, or a `kill-server` from a command line, a key press or an
    /// expired Escape. What the stop queued for the clients, a command
    /// line's reply included, is sent before their connections close.
    pub(crate) fn handle(&mut self, msg: StateMsg) -> Flow {
        let flow = self.handle_message(msg);
        self.settle_closed_panes();
        self.ask_next_confirmation();
        self.ask_next_question();
        self.settle_agent_states();
        if self.is_stopping() { Flow::Stop } else { flow }
    }

    /// Handles one message and returns how the loop goes on, except that a
    /// stop is left to [`State::handle`], which sees it in the state.
    fn handle_message(&mut self, msg: StateMsg) -> Flow {
        match msg {
            StateMsg::ClientConnected { client, tx, peer } => {
                self.add_client(client, tx, self.default_size());
                self.set_peer(client, peer);
                Flow::Continue
            }
            StateMsg::ClientRequest { client, msg } => {
                self.client_request(client, msg);
                Flow::Continue
            }
            StateMsg::ClientGone { client } => {
                // An unregistered client leaving is no removal: it must not
                // stop a server that has just started.
                if !self.has_client(client) {
                    tracing::debug!(%client, "unknown client gone");
                    return Flow::Continue;
                }
                self.remove_client(client);
                Flow::Removed
            }
            StateMsg::Pane(PaneEvent::Output { pane, bytes, next }) => {
                self.pane_read(pane, bytes, next);
                Flow::Continue
            }
            StateMsg::Pane(PaneEvent::Exited { pane, exit }) => {
                removed_if(self.tracking_focus(|state| state.process_exited(pane, exit)))
            }
            StateMsg::PaneStarted { pane, result } => {
                removed_if(self.tracking_focus(|state| state.pane_started(pane, result)))
            }
            StateMsg::DirectoryChecked { pane, id, result } => {
                self.directory_checked(pane, id, result);
                Flow::Continue
            }
            StateMsg::OutboxDrained { client } => {
                // The render after every batch offers the owed host modes.
                tracing::trace!(%client, "outbox drained");
                Flow::Continue
            }
            StateMsg::ConnectionEnded => Flow::Continue,
            StateMsg::StarterGone => Flow::Removed,
            StateMsg::Tick => {
                self.tick();
                Flow::Continue
            }
            StateMsg::Deadline => {
                self.on_deadline();
                Flow::Continue
            }
            StateMsg::Turn => {
                self.take_turn();
                Flow::Continue
            }
            StateMsg::ConfigLoaded { seq, result } => {
                self.config_loaded(seq, *result);
                Flow::Continue
            }
            StateMsg::WaitSearched(report) => {
                self.wait_searched(report);
                Flow::Continue
            }
            StateMsg::ActivityWritten { ticket, result } => {
                self.activity_written(ticket, result);
                Flow::Continue
            }
            StateMsg::ZoneRead { client, zone } => {
                self.zone_read(client, zone);
                Flow::Continue
            }
            StateMsg::Status(report) => {
                self.status_report(report);
                Flow::Continue
            }
            StateMsg::Shutdown => {
                self.stop_server();
                Flow::Continue
            }
        }
    }

    /// Translates a client request into commands and replies with the
    /// result.
    fn client_request(&mut self, client: ClientId, msg: ClientMessage) {
        // A request can arrive after its client was removed (for example
        // when its outbox was found closed); it must not act for nobody.
        if !self.has_client(client) {
            tracing::debug!(%client, "request from an unknown client ignored");
            return;
        }
        let answered = outbox::is_answered(&msg);
        let refusal = self.command_line_refusal(client, &msg);
        let result = match msg {
            _ if refusal.is_some() => Ok(refusal),
            ClientMessage::AgentHello { origin_pane, name } => {
                Ok(Some(self.agent_hello(client, origin_pane, name)))
            }
            ClientMessage::AgentRequest { id, request } => {
                self.agent_request(client, id, request);
                Ok(None)
            }
            msg if self.agent_actor(client).is_some()
                && !matches!(msg, ClientMessage::Hello { .. }) =>
            {
                Ok(Some(ServerMessage::Error {
                    message: AGENT_ONLY.to_owned(),
                }))
            }
            ClientMessage::Hello { .. } => Ok(Some(ServerMessage::Error {
                message: "unexpected hello: the handshake is already done".to_owned(),
            })),
            ClientMessage::NewSession(asked) => self.new_session_request(client, asked),
            ClientMessage::AttachSession {
                target,
                terminal,
                environment,
            } => {
                self.set_environment(client, environment);
                self.attach_request(client, target, terminal)
            }
            ClientMessage::Input(bytes) => {
                self.client_input(client, &bytes);
                Ok(None)
            }
            ClientMessage::HostColors(colors) => {
                self.set_host_colors(client, colors);
                Ok(None)
            }
            ClientMessage::Resize(size) => {
                let cmd = Command::ResizeClient { client, size };
                self.dispatch(&human(client), cmd).map(reply)
            }
            ClientMessage::Command { args, pane } => {
                Ok(self.command_line_request(client, &args, pane))
            }
        };
        let reply = match result {
            Ok(reply) => reply,
            Err(err) => Some(ServerMessage::Error {
                message: err.to_string(),
            }),
        };
        match reply {
            Some(msg) if answered => self.answer(client, msg),
            Some(msg @ ServerMessage::Attached { .. }) => {
                self.send_to(client, msg);
                self.send_host_modes(client);
            }
            Some(msg) => self.send_to(client, msg),
            None => {}
        }
    }

    /// The reply that refuses `msg`, if it is a command line of `client`'s, or
    /// asks for a session as one does, and `client` may not use the command
    /// line. It is worked out before `msg` is parsed, so it tells nothing
    /// about what `msg` names. `None` for an agent's connection, which may
    /// send none of these anyway.
    fn command_line_refusal(
        &mut self,
        client: ClientId,
        msg: &ClientMessage,
    ) -> Option<ServerMessage> {
        if self.agent_actor(client).is_some() {
            return None;
        }
        let request = match msg {
            ClientMessage::Command { args, .. } => args
                .first()
                .and_then(|word| word.split_whitespace().next())
                .unwrap_or_default(),
            ClientMessage::NewSession(_) => "new-session",
            ClientMessage::AttachSession { .. } => "attach-session",
            _ => return None,
        };
        let refused = self.authorize_command_line(client, request).err()?;
        let message = refused.to_string();
        Some(match msg {
            ClientMessage::Command { .. } => ServerMessage::CommandResult {
                error: Some(message),
                output: String::new(),
            },
            _ => ServerMessage::Error { message },
        })
    }

    /// Records the size and the erase character of the client's terminal, then
    /// attaches it, so the session is sized for it before its first frame.
    pub(super) fn attach_request(
        &mut self,
        client: ClientId,
        target: Option<String>,
        terminal: HostTerminal,
    ) -> Result<Option<ServerMessage>, CommandError> {
        let size = terminal.size;
        self.dispatch(&human(client), Command::ResizeClient { client, size })?;
        self.set_erase(client, terminal.erase);
        let session = self.find_session(target)?;
        let outcome = self.dispatch(&human(client), Command::show_session(client, session))?;
        Ok(reply(outcome))
    }
}
