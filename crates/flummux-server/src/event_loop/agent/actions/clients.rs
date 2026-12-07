//! The requests that reach the clients of a session: `display-message` and
//! `detach-client`. The commands behind them address one client, so each
//! request runs its command once per client attached to the session.

use flummux_protocol::AgentReply;

use super::super::Reply;
use crate::command::{Actor, Command};
use crate::model::{ClientId, PaneId, SessionId};
use crate::state::State;

/// The longest message an agent may show, in bytes: it is stored for every
/// client it reaches.
const MAX_MESSAGE_BYTES: usize = 1024;

/// The reply to showing `text` on every client attached to `session`, or,
/// when that is `None`, to the session that holds the agent's origin pane
/// `origin`.
pub(in crate::event_loop::agent) fn display_message(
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
    let show = |client| Command::DisplayMessage {
        client,
        text: text.to_owned(),
    };
    fan_out(state, actor, origin, session, show)
}

/// The reply to detaching every client attached to `session`, or, when that
/// is `None`, to the session that holds the agent's origin pane `origin`.
pub(in crate::event_loop::agent) fn detach_clients(
    state: &mut State,
    actor: &Actor,
    origin: Option<PaneId>,
    session: Option<u32>,
) -> Reply {
    fan_out(state, actor, origin, session, |client| {
        Command::DetachClient { client }
    })
}

/// Dispatches the command `command` makes for each client attached to
/// `session`, in id order, as `actor`. Each is judged by policy on its own.
/// The first error stops the rest and is the answer.
fn fan_out(
    state: &mut State,
    actor: &Actor,
    origin: Option<PaneId>,
    session: Option<u32>,
    command: impl Fn(ClientId) -> Command,
) -> Reply {
    let result = state
        .target(session, origin, SessionId, |focus| focus.session)
        .map_err(|err| err.to_string())
        .and_then(|session| {
            let clients = state.clients_attached_to(session);
            if clients.is_empty() {
                return Err(format!("no client attached to ${}", session.0));
            }
            clients.into_iter().try_for_each(|client| {
                let run = state.dispatch(actor, command(client));
                run.map(drop).map_err(|err| err.to_string())
            })
        });
    Reply::Now(result.map(|()| AgentReply::Done))
}
