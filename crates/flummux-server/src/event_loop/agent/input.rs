//! What an agent types (issue #17): `SendKeys`, literal text and named keys
//! written to a pane as one [`Command::SendInput`], so policy judges the call
//! once and the pane's backlog takes it whole or not at all.
//!
//! A key name is read by the command line's own parser (`Key`'s `FromStr`)
//! and encoded for the pane's modes by its own encoder ([`typed_bytes`]), so
//! an agent types what `send-keys` would. Text is written as it is, control
//! bytes and escape sequences included, and never wrapped in paste brackets,
//! whatever the pane's modes.

use flummux_protocol::{AgentReply, AgentRequest, KeyInput};

use super::{Reply, unmapped};
use crate::bindings::{SendKey, typed_bytes};
use crate::command::{Actor, Command, CommandError, Outcome};
use crate::keys::Key;
use crate::model::PaneId;
use crate::state::State;

/// The most items one call may type.
const MAX_ITEMS: usize = 1024;
/// How many characters of an unknown key's name an error shows.
const SHOWN_NAME: usize = 32;

/// Why a call is refused before it is dispatched.
#[derive(Debug, thiserror::Error)]
enum Refusal {
    /// More than [`MAX_ITEMS`] items.
    #[error("too many items to type at once: {0}, send-keys takes at most {MAX_ITEMS}")]
    TooMany(usize),
    /// A key name the command line's parser does not know, as [`shown`].
    #[error("unknown key {0:?}: name keys as send-keys does, like \"Enter\", \"C-c\" or \"Up\"")]
    UnknownKey(String),
    /// No pane to aim at: the agent was started in no pane, or the pane it
    /// was started in has closed.
    #[error(transparent)]
    Target(#[from] CommandError),
    /// The items encode to no bytes.
    #[error("nothing to type: send-keys needs at least one key or some text")]
    Nothing,
    /// The items encode to more bytes than a pane's input backlog holds.
    #[error("too much to type at once: {bytes} bytes, a pane's input holds at most {limit}")]
    TooLong {
        /// How many bytes the items encode to.
        bytes: usize,
        /// How many a pane's input backlog holds.
        limit: usize,
    },
}

/// Types the items of `request` from `actor`, whose origin pane is `origin`,
/// into its pane. A request other than `SendKeys` is not this module's.
pub(super) fn answer(
    state: &mut State,
    actor: &Actor,
    origin: Option<PaneId>,
    request: AgentRequest,
) -> Reply {
    let AgentRequest::SendKeys { pane, keys } = request else {
        return unmapped(state, actor, origin, request);
    };
    match send_keys(state, origin, pane, keys) {
        Ok(cmd) => state.run(actor, Ok(cmd), done),
        Err(refusal) => Reply::Now(Err(refusal.to_string())),
    }
}

/// The command that types `keys` into `pane`, or the agent's origin pane
/// `origin` when it is `None`.
///
/// The item count and key names are checked first. The emptiness and size
/// checks use the bytes encoded for the pane's modes, or default modes for a
/// pane the state cannot find. Modes change only which bytes a key sends,
/// never how many, so these checks answer the same whether or not the pane
/// exists. Dispatch and policy answer for the pane itself, so a refusal never
/// says whether a pane exists.
fn send_keys(
    state: &State,
    origin: Option<PaneId>,
    pane: Option<u32>,
    keys: Vec<KeyInput>,
) -> Result<Command, Refusal> {
    if keys.len() > MAX_ITEMS {
        return Err(Refusal::TooMany(keys.len()));
    }
    let keys = keys
        .into_iter()
        .map(send_key)
        .collect::<Result<Vec<_>, _>>()?;
    let pane = state.target(pane, origin, PaneId, |focus| focus.pane)?;
    let bytes = typed_bytes(&keys, state.pane_modes(pane).unwrap_or_default());
    let limit = state.input_backlog();
    if bytes.is_empty() {
        return Err(Refusal::Nothing);
    }
    if bytes.len() > limit {
        let bytes = bytes.len();
        return Err(Refusal::TooLong { bytes, limit });
    }
    Ok(Command::SendInput {
        pane,
        bytes,
        typed: true,
    })
}

/// What `item` types: its text as it is, or the key its name parses to.
fn send_key(item: KeyInput) -> Result<SendKey, Refusal> {
    match item {
        KeyInput::Text(text) => Ok(SendKey::Text(text)),
        KeyInput::Key(name) => name
            .parse::<Key>()
            .map(SendKey::Key)
            .map_err(|_| Refusal::UnknownKey(shown(&name))),
    }
}

/// `name` cut to its first [`SHOWN_NAME`] characters, marked with `…` when
/// it was longer, so an error about it stays small.
fn shown(name: &str) -> String {
    match name.char_indices().nth(SHOWN_NAME) {
        Some((cut, _)) => format!("{}…", &name[..cut]),
        None => name.to_owned(),
    }
}

/// The reply to the dispatched command: done once the input is queued.
fn done(_: &State, outcome: Outcome) -> Result<Reply, Outcome> {
    match outcome {
        Outcome::InputSent => Ok(Reply::Now(Ok(AgentReply::Done))),
        other => Err(other),
    }
}
