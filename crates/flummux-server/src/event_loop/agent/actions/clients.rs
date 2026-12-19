//! The requests that reach the clients of a session: `display-message` and
//! `detach-client`. The commands behind them address one client, so each
//! request runs its command once per client attached to the session.

use flummux_protocol::AgentReply;

use super::super::{Confirming, Reply};
use crate::command::{Actor, Ask, Command, CommandError, DisplayText};
use crate::model::{ClientId, PaneId, SessionId};
use crate::state::State;

/// The longest message an agent may show, in bytes: it is stored for every
/// client it reaches.
const MAX_MESSAGE_BYTES: usize = 1024;

/// The reply to showing `text` on every client attached to `session`, or,
/// when that is `None`, to the session that holds the agent's origin pane
/// `origin`.
pub(super) fn display_message(
    state: &mut State,
    actor: &Actor,
    origin: Option<PaneId>,
    session: Option<u32>,
    text: &str,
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
    };
    fan_out(state, actor, origin, session, show)
}

/// The reply to detaching every client attached to `session`, or, when that
/// is `None`, to the session that holds the agent's origin pane `origin`.
pub(super) fn detach_clients(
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
/// about one, the person is asked once for it and the ones after it, and the
/// request is answered `Done` once they have run.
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
                    map: Box::new(|_, _| Reply::Now(Ok(AgentReply::Done))),
                });
            }
            Err(err) => return Reply::Now(Err(err.to_string())),
        }
    }
    Reply::Now(Ok(AgentReply::Done))
}
