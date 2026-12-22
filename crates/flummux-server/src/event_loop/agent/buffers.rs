//! The paste buffer requests an agent sends (issue #26): writing, renaming,
//! pasting, deleting and listing buffers. Each runs the command the command
//! line runs, so policy judges them by who wrote each buffer, and a paste
//! is typing into the pane.
//!
//! `set-buffer`'s clipboard goes to the attached client used most recently,
//! or, when a person is asked first, to the client that confirms it; with
//! none attached the request fails before it runs, as a message to a session
//! with no client does.

use flummux_protocol::{AgentReply, AgentRequest, BufferInfo};

use super::{Reply, unmapped};
use crate::buffers::PASTE_SEPARATOR;
use crate::command::{Actor, BufferRow, Command, CommandError, Outcome};
use crate::model::{ClientId, PaneId, hidden_marked};
use crate::state::State;

/// The reply to `request`, a paste buffer request from `actor`, whose
/// origin pane is `origin`. A request that is not one is answered by
/// [`unmapped`]: [`route`](super::State::route) never sends one here.
pub(super) fn answer(
    state: &mut State,
    actor: &Actor,
    origin: Option<PaneId>,
    request: AgentRequest,
) -> Reply {
    let renamed = match &request {
        AgentRequest::RenameBuffer { new_name, .. } => Some(new_name.clone()),
        _ => None,
    };
    let cmd = match request {
        AgentRequest::SetBuffer {
            name,
            text,
            append,
            clipboard,
        } => clipboard_client(state, clipboard).map(|clipboard| Command::SetBuffer {
            name,
            text,
            append,
            clipboard,
            shown: None,
            pin: None,
        }),
        AgentRequest::RenameBuffer { name, new_name } => Ok(Command::RenameBuffer {
            name,
            new_name,
            pin: None,
        }),
        AgentRequest::PasteBuffer {
            pane,
            name,
            delete,
            bracket,
            separator,
        } => state
            .target(pane, origin, PaneId, |focus| focus.pane)
            .map(|pane| Command::PasteBuffer {
                pane,
                name,
                delete,
                bracket,
                separator: separator.unwrap_or_else(|| PASTE_SEPARATOR.to_owned()),
                shown: None,
                pin: None,
            }),
        AgentRequest::DeleteBuffer { name } => Ok(Command::DeleteBuffer { name, pin: None }),
        AgentRequest::ListBuffers => Ok(Command::ListBuffers),
        request => return unmapped(state, actor, origin, request),
    };
    state.run(actor, cmd, move |_, outcome| reply(outcome, renamed))
}

/// The client whose host clipboard a `set-buffer` with `clipboard` sets:
/// the attached client used most recently; none without `clipboard`.
///
/// # Errors
///
/// [`CommandError::NoClient`] when `clipboard` is set and no client is
/// attached.
fn clipboard_client(state: &State, clipboard: bool) -> Result<Option<ClientId>, CommandError> {
    if !clipboard {
        return Ok(None);
    }
    state
        .most_recent_client()
        .map(Some)
        .ok_or(CommandError::NoClient)
}

/// The reply to a buffer command's `outcome`. A rename answers as a write
/// of the buffer by its new name, `renamed`, so `set-buffer` has one reply
/// whether it writes or renames.
fn reply(outcome: Outcome, renamed: Option<String>) -> Result<Reply, Outcome> {
    let reply = match outcome {
        Outcome::BufferSet { name, clipboard } => AgentReply::BufferSet { name, clipboard },
        Outcome::BufferRenamed => AgentReply::BufferSet {
            name: renamed,
            clipboard: false,
        },
        Outcome::BufferDeleted => AgentReply::Done,
        Outcome::Pasted { typed, output_at } => AgentReply::Pasted { typed, output_at },
        Outcome::BuffersListed { rows } => AgentReply::Buffers {
            buffers: rows.into_iter().map(buffer_info).collect(),
        },
        other => return Err(other),
    };
    Ok(Reply::Now(Ok(reply)))
}

/// `row` as the wire describes a buffer. Its text can come from anyone, a
/// pane's program included, so each control, bidi formatting or zero-width
/// character in the sample is made U+FFFD ([`hidden_marked`]), as a pane's
/// title is.
fn buffer_info(row: BufferRow) -> BufferInfo {
    BufferInfo {
        name: row.name,
        bytes: u32::try_from(row.bytes).unwrap_or(u32::MAX),
        automatic: row.automatic,
        agent: row.writer.map(|agent| agent.0),
        sample: hidden_marked(row.sample),
    }
}
