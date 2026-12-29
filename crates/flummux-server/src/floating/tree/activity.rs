//! The view of what the agents of a pane did, which `choose-tree -A` shows in
//! place of its list. Pure: the state gives it the entries.

use super::{Action, action};
use crate::keys::Key;
use crate::local_time::Zone;
use crate::model::PaneId;
use crate::render::{Wrap, wrap};

/// The columns that the further rows of an entry are indented by, so that no
/// text of an agent's starts a row as an entry does.
const INDENT: &str = "  ";

/// The view of what the agents of one pane did, open over a list of agents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ActivityView {
    /// The pane.
    pub(crate) pane: PaneId,
    /// The time zone its times are written in; `None` until it has been read.
    pub(crate) zone: Option<Zone>,
    /// What [`AgentHistory::changes`](crate::state::AgentHistory::changes) was
    /// when the view was last drawn.
    pub(crate) drawn: u64,
}

impl ActivityView {
    /// A view of what the agents of `pane` did.
    pub(crate) fn new(pane: PaneId) -> ActivityView {
        ActivityView {
            pane,
            zone: None,
            drawn: 0,
        }
    }
}

/// Whether `key` goes back from the view to the list.
pub(crate) fn quits(key: Key) -> bool {
    action(key) == Some(Action::Quit)
}

/// The rows of `entry` in a body `cols` columns wide, each but the first
/// indented.
pub(crate) fn wrapped(entry: &str, cols: u16) -> Vec<String> {
    let indent = u16::try_from(INDENT.len()).unwrap_or(u16::MAX);
    let rows = wrap(entry, cols.saturating_sub(indent), Wrap::Words);
    rows.into_iter()
        .enumerate()
        .map(|(at, row)| {
            if at == 0 {
                row
            } else {
                format!("{INDENT}{row}")
            }
        })
        .collect()
}
