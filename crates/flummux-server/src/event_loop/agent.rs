//! How the state task answers agents: the hello that makes a connection one,
//! and the typed requests it sends after. Each request is first admitted
//! against the registry of pending replies (`state/pending.rs`): one reusing
//! the id of a request still waiting, or sent while its agent has the most
//! replies waiting, is refused, and `Cancel`, `WithdrawPrompt` and
//! `AwaitPrompt` are answered here. Any other is routed to the child module
//! for its group (`input` types, `read` captures and lists, `buffers` keeps
//! paste buffers, `actions` changes everything else), which runs it as a [`Command`] through
//! [`State::dispatch`], as the agent, and gives one [`Reply`]. That reply is
//! delivered here, carrying the request's id, now or later, through the
//! registry: a split's, for example, once the pane it created has started or
//! failed to start, and a command the policy asks the user about once the user
//! has answered, and, if they allowed it, it has run.

/// The paste buffer requests, as a pattern: [`State::route`] sends them to
/// [`buffers::answer`], and [`actions::answer`] names them as not its own.
macro_rules! buffer_request {
    () => {
        (AgentRequest::SetBuffer { .. }
            | AgentRequest::RenameBuffer { .. }
            | AgentRequest::PasteBuffer { .. }
            | AgentRequest::DeleteBuffer { .. }
            | AgentRequest::ListBuffers)
    };
}

/// The requests that read, as a pattern: [`State::route`] sends them to
/// [`read::answer`], and [`actions::answer`] names them as not its own.
macro_rules! read_request {
    () => {
        (AgentRequest::CapturePane { .. }
            | AgentRequest::ListSessions
            | AgentRequest::ListWindows { .. }
            | AgentRequest::ListPanes { .. }
            | AgentRequest::WaitPane { .. })
    };
}

/// The requests [`State::admit`] answers itself, as a pattern:
/// [`actions::answer`] names them as not its own.
macro_rules! admission_request {
    () => {
        (AgentRequest::Cancel { .. }
            | AgentRequest::WithdrawPrompt { .. }
            | AgentRequest::AwaitPrompt { .. })
    };
}

mod actions;
mod buffers;
mod input;
mod read;

use flummux_protocol::{AgentReply, AgentRequest, ServerMessage};

use crate::command::{
    Actor, Ask, Command, CommandError, CommandKind, Outcome, QuestionError, check_question_id,
};
use crate::model::{ClientId, Focus, PaneId};
use crate::outbox;
use crate::state::{Awaiting, MAX_PENDING, State, Then, Ticket, Waited};

/// The reply to a request from a connection that has not said hello.
const NOT_AN_AGENT: &str = "not an agent: send AgentHello first";
/// What an agent is told when it sends a request meant for a person.
pub(super) const AGENT_ONLY: &str = "an agent connection sends only agent requests";
/// What an agent is told for a request this server does not answer. Every
/// request is mapped by the group [`State::route`] hands it to, so this is a
/// guard that nothing reaches.
const UNSUPPORTED: &str = "this flummux server does not support this request yet";
/// What an agent is told when its command made an outcome its request has no
/// reply for: a bug in the server.
const NO_REPLY: &str = "internal error: no reply for this request";

/// How an agent narrows a listing: the listing tools' `target`.
const LIST_LESS: &str = "list less with target";
/// How an agent reads fewer lines: `capture-pane`'s `start` and `end`.
const FEWER_LINES: &str = "choose fewer lines with start and end";

/// When an agent hears how its request went.
enum Reply {
    /// At once.
    Now(Result<AgentReply, String>),
    /// Later, by this entry of the registry of pending replies, which
    /// answers the request itself when its event comes or the registry ends
    /// it.
    Later(Box<dyn Awaiting>),
    /// Once the user has answered for these commands, which the policy asks
    /// about.
    Confirm(Confirming),
    /// The command's outcome is one its request has no reply for: a bug in
    /// the server, logged with the request's id when it is delivered.
    Internal,
}

impl Reply {
    /// The reply to a request that waits for a question, or that broke a rule.
    fn waited(waited: Result<Waited, QuestionError>) -> Reply {
        match waited {
            Ok(waited) => waited.map_or_else(Reply::Now, Reply::Later),
            Err(refused) => Reply::Now(Err(refused.to_string())),
        }
    }
}

/// Commands an agent asked for that wait for the user's answer, and how
/// their outcomes become the reply.
struct Confirming {
    /// The agent they run as.
    actor: Actor,
    /// The commands, in the order they run.
    commands: Vec<Command>,
    /// The kinds the policy asked about.
    kinds: Vec<CommandKind>,
    /// The reply to the commands' outcomes, once they have run.
    map: Map,
}

/// How the outcomes of confirmed commands, one per command in order, become
/// the reply.
type Map = Box<dyn FnOnce(&mut State, Vec<Outcome>) -> Reply + Send>;

/// A group's answer to a request that is not its own: that this server does
/// not support it. A match over every [`AgentRequest`] needs the arm, and
/// [`State::route`] never sends a request to the wrong group.
fn unmapped(_: &mut State, _: &Actor, _: Option<PaneId>, _: AgentRequest) -> Reply {
    Reply::Now(Err(UNSUPPORTED.to_owned()))
}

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

    /// Runs request `id` from `client` as its agent and answers it, or
    /// refuses it if `client` has not said hello.
    pub(super) fn agent_request(&mut self, client: ClientId, id: u64, request: AgentRequest) {
        let answered = outbox::is_answered_agent_request(&request);
        let reply = match self.agent_actor(client) {
            Some(actor @ Actor::Agent { origin_pane, .. }) => {
                self.admit(client, id, &actor, origin_pane, request)
            }
            _ => Reply::Now(Err(NOT_AN_AGENT.to_owned())),
        };
        self.deliver_agent_reply(client, id, reply, answered);
    }

    /// The reply to `request`, request `id` from `actor`, the agent on
    /// `client`, whose origin pane is `origin`.
    ///
    /// A request whose id is still waiting for its reply is refused, and so
    /// is every request but `Cancel` and `WithdrawPrompt` while the agent has
    /// the most replies waiting it may have (`MAX_PENDING`), before it runs.
    /// A question that no request waits for counts as one that does, but not
    /// against an `AwaitPrompt`, which takes its place.
    /// `Cancel` ends the waiting reply it names, if there is one, and
    /// `WithdrawPrompt` the agent's own question it names; each is answered
    /// `Done`, whether or not there was one, and needs no permission, since
    /// it only gives up what the agent asked for. Nor does `AwaitPrompt`,
    /// which waits for what the agent was allowed to ask. Every other request
    /// is [`route`](Self::route)d.
    fn admit(
        &mut self,
        client: ClientId,
        id: u64,
        actor: &Actor,
        origin: Option<PaneId>,
        request: AgentRequest,
    ) -> Reply {
        let most = match request {
            AgentRequest::Cancel { .. } | AgentRequest::WithdrawPrompt { .. } => None,
            AgentRequest::AwaitPrompt { .. } => Some(MAX_PENDING),
            _ => Some(MAX_PENDING.saturating_sub(self.questions.unawaited(actor.agent()))),
        };
        if let Err(err) = self.pending.check(Ticket::agent(client, id), most) {
            return Reply::Now(Err(err.to_string()));
        }
        match request {
            AgentRequest::Cancel { id: cancelled } => {
                self.cancel_request(Ticket::agent(client, cancelled));
                Reply::Now(Ok(AgentReply::Done))
            }
            AgentRequest::WithdrawPrompt { id } => {
                if let Err(err) = check_question_id(&id) {
                    return Reply::Now(Err(err.to_string()));
                }
                self.withdraw_question(client, actor, id);
                Reply::Now(Ok(AgentReply::Done))
            }
            AgentRequest::AwaitPrompt { id, wait_ms } => {
                Reply::waited(self.await_question(actor, id, wait_ms))
            }
            request => self.route(actor, origin, request),
        }
    }

    /// The reply to `request` from `actor`, whose origin pane is `origin`,
    /// from the child module for its group.
    ///
    /// Every request has a group: typing (`SendKeys`) goes to
    /// [`input::answer`], the capture, the three listings and the wait
    /// (`WaitPane`) to [`read::answer`], the paste buffer requests to
    /// [`buffers::answer`], and every other request, the actions, to
    /// [`actions::answer`], whose `match` names every request.
    /// `Cancel`, `WithdrawPrompt` and `AwaitPrompt` never come here:
    /// [`State::admit`] answers them. Each group maps every request it is
    /// handed, so none reaches [`unmapped`] through here.
    fn route(&mut self, actor: &Actor, origin: Option<PaneId>, request: AgentRequest) -> Reply {
        match request {
            request @ AgentRequest::SendKeys { .. } => input::answer(self, actor, origin, request),
            request @ read_request!() => read::answer(self, actor, origin, request),
            request @ buffer_request!() => buffers::answer(self, actor, origin, request),
            request => actions::answer(self, actor, origin, request),
        }
    }

    /// Sends `reply` to request `id` from `client`, now or later, through
    /// the registry of pending replies. Every reply to an [`AgentRequest`]
    /// passes through here, and a late one is held here, so a rule about how
    /// those replies are queued belongs here.
    ///
    /// When `answered`, the request is one [`outbox::is_answered`] counts,
    /// and its reply, whatever it is, is queued as its answer: the
    /// connection reads the agent's next request only once it is settled.
    /// Such a reply may wait only for the user's answer, which settles it
    /// whichever way the prompt ends (a connection that is gone has no reader
    /// left to hold), so the connection's reader is held until then. One that would wait for anything else is a server bug,
    /// logged and answered at once with an internal error.
    fn deliver_agent_reply(&mut self, client: ClientId, id: u64, reply: Reply, answered: bool) {
        match reply {
            Reply::Internal => {
                tracing::warn!(%client, id, "no reply for the outcome of an agent request");
                let internal = Reply::Now(Err(NO_REPLY.to_owned()));
                self.deliver_agent_reply(client, id, internal, answered);
            }
            Reply::Now(result) => {
                if let Err(err) = &result {
                    self.log_failed_request(client, id, err);
                }
                if answered {
                    self.answer_agent(client, id, result);
                } else {
                    self.send_agent_reply(client, id, result);
                }
            }
            Reply::Later(_) if answered => {
                tracing::warn!(%client, id, "an answered agent request would wait");
                self.answer_agent(client, id, Err(NO_REPLY.to_owned()));
            }
            Reply::Later(mut entry) => {
                entry.begin(self);
                self.pending.hold(Ticket::agent(client, id), entry);
            }
            Reply::Confirm(confirming) => self.confirm_reply(client, id, confirming, answered),
        }
    }

    /// Holds `confirming`, the commands of request `id` from `client`, until
    /// the user answers. Allowed, they run, judged again by the policy in
    /// force, and their reply is delivered as any other under the same id,
    /// so one that answers later still answers once. Refused or ended, the
    /// request is answered with why. Either reply is its answer when
    /// `answered`, as [`Self::deliver_agent_reply`] says.
    fn confirm_reply(&mut self, client: ClientId, id: u64, confirming: Confirming, answered: bool) {
        let Confirming {
            actor,
            commands,
            kinds,
            map,
        } = confirming;
        let then: Then = Box::new(move |state, answer| {
            let reply = match answer {
                Ok(confirmed) => {
                    let outcomes = state.dispatch_confirmed(confirmed);
                    replied(state, outcomes, map)
                }
                Err(text) => Reply::Now(Err(text)),
            };
            state.deliver_agent_reply(client, id, reply, answered);
        });
        let ticket = Ticket::agent(client, id);
        self.confirm_later(ticket, actor, commands, kinds, None, then);
    }

    /// Logs that request `id` from `client` failed with `err`, naming the
    /// agent when `client` is one.
    fn log_failed_request(&self, client: ClientId, id: u64, err: &str) {
        let agent = match self.agent_actor(client) {
            Some(Actor::Agent { id: agent, .. }) => Some(agent),
            _ => None,
        };
        let label = agent.and_then(|agent| self.agent_label(agent));
        let agent = agent.map(tracing::field::display);
        tracing::debug!(%client, id, err, agent, label, "agent request failed");
    }

    /// What a request's target of `id` stands for: `named(id)` when it names
    /// one, unchecked, so policy and dispatch answer for it, and otherwise
    /// `holding` the focus of the agent's origin pane `origin`.
    ///
    /// # Errors
    ///
    /// [`CommandError::NoOriginPane`] when `id` is `None` and the agent was
    /// not started in a pane, and [`CommandError::PaneNotFound`] when its
    /// origin pane has closed since.
    fn target<T>(
        &self,
        id: Option<u32>,
        origin: Option<PaneId>,
        named: fn(u32) -> T,
        holding: fn(Focus) -> T,
    ) -> Result<T, CommandError> {
        if let Some(id) = id {
            return Ok(named(id));
        }
        let origin = origin.ok_or(CommandError::NoOriginPane)?;
        let focus = self
            .focus_of_pane(origin)
            .ok_or(CommandError::PaneNotFound(origin))?;
        Ok(holding(focus))
    }

    /// Dispatches `cmd` as `actor` and turns its outcome into a reply with
    /// `reply`. A command that could not be made or failed is answered with
    /// its error, in the tools' terms ([`in_tool_terms`]). An outcome `reply`
    /// hands back is a server bug: it is answered [`Reply::Internal`]. A
    /// command the policy asks the user about waits for the answer, as
    /// [`Reply::Confirm`].
    fn run(
        &mut self,
        actor: &Actor,
        cmd: Result<Command, CommandError>,
        reply: impl FnOnce(&mut State, Outcome) -> Result<Reply, Outcome> + Send + 'static,
    ) -> Reply {
        let one = |state: &mut State, outcome| reply(state, outcome).unwrap_or(Reply::Internal);
        match cmd.and_then(|cmd| self.dispatch(actor, cmd)) {
            Err(CommandError::NeedsConfirmation(ask)) => {
                let Ask { command, kinds } = *ask;
                Reply::Confirm(Confirming {
                    actor: *actor,
                    commands: vec![command],
                    kinds,
                    map: Box::new(move |state, outcomes| {
                        match <[Outcome; 1]>::try_from(outcomes) {
                            Ok([outcome]) => one(state, outcome),
                            Err(_) => Reply::Internal,
                        }
                    }),
                })
            }
            outcome => replied(self, outcome, one),
        }
    }
}

/// The reply to `result`, the outcome of what an agent asked for: `map`'s
/// for an outcome, and for an error the error in the tools' terms
/// ([`in_tool_terms`]).
fn replied<T>(
    state: &mut State,
    result: Result<T, CommandError>,
    map: impl FnOnce(&mut State, T) -> Reply,
) -> Reply {
    match result {
        Ok(outcome) => map(state, outcome),
        Err(err) => Reply::Now(Err(in_tool_terms(err).to_string())),
    }
}

/// `err` with its hint on how to read less, which names the command line's
/// flags, naming the tools' parameters instead. Any other error is as it is.
fn in_tool_terms(err: CommandError) -> CommandError {
    match err {
        CommandError::ListingTooLong {
            limit,
            narrow: Some(_),
        } => CommandError::ListingTooLong {
            limit,
            narrow: Some(LIST_LESS),
        },
        CommandError::CaptureTooLarge {
            lines, cols, limit, ..
        } => CommandError::CaptureTooLarge {
            lines,
            cols,
            limit,
            narrow: FEWER_LINES,
        },
        CommandError::CaptureTextTooLarge { limit, .. } => CommandError::CaptureTextTooLarge {
            limit,
            narrow: FEWER_LINES,
        },
        other => other,
    }
}
