//! The requests that reach clients: `display-message` and `detach-client`,
//! whose commands address one client, so that each request runs its command
//! once per client attached to a session; and `prompt-user`, whose question
//! goes to the client used most recently.

use flummux_config::{BoxPosition, MessageType};
use flummux_protocol::{
    AgentReply, AgentRequest, MAX_MESSAGE_MS, MessageKind, MessagePosition, PromptOption,
};

use super::super::{Confirming, Reply, replied};
use crate::command::{
    Actor, Ask, Choice, Command, CommandError, DisplayText, MessageOverrides, QuestionError,
    QuestionText, check_question_id, question_lasts, question_wait,
};
use crate::model::{ClientId, PaneId, SessionId};
use crate::same_variants::same_variants;
use crate::settings::lasting;
use crate::state::{Asking, State, Waited};

/// The longest message an agent may show, in bytes: it is stored for every
/// client it reaches.
const MAX_MESSAGE_BYTES: usize = 1024;

/// The reply to `request`, one of the three that reach clients, from `actor`,
/// whose origin pane is `origin`.
pub(super) fn answer(
    state: &mut State,
    actor: &Actor,
    origin: Option<PaneId>,
    request: AgentRequest,
) -> Reply {
    match request {
        AgentRequest::DisplayMessage {
            session,
            text,
            kind,
            position,
            display_time_ms,
        } => match overrides(kind, position, display_time_ms) {
            Ok(overrides) => display_message(state, actor, origin, session, &text, overrides),
            Err(why) => Reply::Now(Err(why)),
        },
        AgentRequest::DetachClient { session } => detach_clients(state, actor, origin, session),
        AgentRequest::PromptUser {
            id,
            title,
            text,
            options,
            multiple,
            allow_text,
            timeout_ms,
            wait_ms,
        } => {
            let choice = |option: PromptOption| Choice {
                label: option.label,
                description: option.description,
            };
            let asks = QuestionText {
                title,
                text,
                options: options.into_iter().map(choice).collect(),
                multiple,
                allow_text,
            };
            Reply::waited(ask(state, actor, id, asks, timeout_ms, wait_ms))
        }
        _ => Reply::Internal,
    }
}

/// What the call gets that asks a person `asks` as `actor`'s question `id`,
/// for `timeout_ms` milliseconds, and waits for `wait_ms`: its reply later, or
/// now, if the question is over before it can wait. The policy judges it before
/// anything is said of the person's side: whether anyone is there to ask, or
/// whether it would show.
///
/// # Errors
///
/// [`QuestionError`] for a request that breaks a rule, whatever the policy.
fn ask(
    state: &mut State,
    actor: &Actor,
    id: String,
    asks: QuestionText,
    timeout_ms: Option<u64>,
    wait_ms: Option<u64>,
) -> Result<Waited, QuestionError> {
    check_question_id(&id)?;
    asks.check()?;
    let lasts = question_lasts(timeout_ms)?;
    let wait = wait_ms.map(question_wait).transpose()?;
    if state.has_question(actor, &id) {
        return Err(QuestionError::IdInUse(id));
    }
    let until = wait.map(|wait| state.now() + wait);
    let asking = Asking {
        actor: *actor,
        id,
        asks: asks.clone(),
        lasts,
    };
    Ok(match state.dispatch(actor, Command::PromptUser(asks)) {
        Ok(_) => state.ask_question(asking, until),
        Err(CommandError::NeedsConfirmation(ask)) => state.confirm_question(asking, *ask, until),
        Err(err) => Err(Err(err.to_string())),
    })
}

/// How a message is shown whose request names `kind`, `position` and
/// `display_time_ms`, or why it is refused: a time over [`MAX_MESSAGE_MS`],
/// since no key closes a box that has a time limit.
fn overrides(
    kind: Option<MessageKind>,
    position: Option<MessagePosition>,
    display_time_ms: Option<u32>,
) -> Result<MessageOverrides, String> {
    if let Some(ms) = display_time_ms.filter(|&ms| ms > MAX_MESSAGE_MS) {
        return Err(format!(
            "display_time must be at most {MAX_MESSAGE_MS} ms, not {ms}; 0 keeps the message \
             until a key"
        ));
    }
    Ok(MessageOverrides {
        kind: kind.map(type_of),
        position: position.map(position_of),
        lasts: display_time_ms.map(lasting),
    })
}

same_variants! {
    /// The type `kind` names.
    fn type_of(MessageKind => MessageType) { Box, Line }
}

same_variants! {
    /// The position `position` names.
    fn position_of(MessagePosition => BoxPosition) {
        TopLeft,
        Top,
        TopRight,
        Center,
        BottomLeft,
        Bottom,
        BottomRight,
    }
}

/// The reply to showing `text` on every client attached to `session`, or,
/// when that is `None`, to the session that holds the agent's origin pane
/// `origin`, shown as `[options.message]` says where `overrides` does not.
fn display_message(
    state: &mut State,
    actor: &Actor,
    origin: Option<PaneId>,
    session: Option<u32>,
    text: &str,
    overrides: MessageOverrides,
) -> Reply {
    if text.len() > MAX_MESSAGE_BYTES {
        let long = format!(
            "message is too long: {} bytes, at most {MAX_MESSAGE_BYTES}",
            text.len()
        );
        return Reply::Now(Err(long));
    }
    let show = |client, _| Command::DisplayMessage {
        client,
        text: DisplayText::plain(text),
        overrides,
    };
    fan_out(state, actor, origin, session, show)
}

/// The reply to detaching every client attached to `session`, or, when that
/// is `None`, to the session that holds the agent's origin pane `origin`.
fn detach_clients(
    state: &mut State,
    actor: &Actor,
    origin: Option<PaneId>,
    session: Option<u32>,
) -> Reply {
    fan_out(state, actor, origin, session, |client, session| {
        Command::DetachClient {
            client,
            from: Some(session),
        }
    })
}

/// Dispatches the command `command` makes for each client attached to
/// `session`, given that client and `session`, in id order, as `actor`. Each is judged by policy on its own.
/// The first error stops the rest and is the answer. When the policy asks
/// about one, the person is asked once for it and the ones after it. Once
/// allowed, they run for the clients that still show `session`, and the
/// request fails if none does.
fn fan_out(
    state: &mut State,
    actor: &Actor,
    origin: Option<PaneId>,
    session: Option<u32>,
    command: impl Fn(ClientId, SessionId) -> Command,
) -> Reply {
    let session = match state.target(session, origin, SessionId, |focus| focus.session) {
        Ok(session) => session,
        Err(err) => return Reply::Now(Err(err.to_string())),
    };
    let clients = state.clients_attached_to(session);
    if clients.is_empty() {
        return Reply::Now(Err(format!("no client attached to ${}", session.0)));
    }
    let mut commands = clients.into_iter().map(|client| command(client, session));
    while let Some(next) = commands.next() {
        match state.dispatch(actor, next) {
            Ok(_) => {}
            Err(CommandError::NeedsConfirmation(ask)) => {
                let Ask { command, kinds } = *ask;
                return Reply::Confirm(Confirming {
                    actor: *actor,
                    commands: std::iter::once(command).chain(commands).collect(),
                    kinds,
                    run: Box::new(move |state, confirmed| {
                        let outcomes = state.dispatch_confirmed_to(session, confirmed);
                        replied(state, outcomes, |_, reached| {
                            if reached.is_empty() {
                                let left =
                                    format!("every client asked about has left ${}", session.0);
                                Reply::Now(Err(left))
                            } else {
                                Reply::Now(Ok(AgentReply::Done))
                            }
                        })
                    }),
                });
            }
            Err(err) => return Reply::Now(Err(err.to_string())),
        }
    }
    Reply::Now(Ok(AgentReply::Done))
}
