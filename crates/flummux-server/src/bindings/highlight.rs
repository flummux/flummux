//! The binding for `highlight-pane`, with the pane it names not yet resolved.

use super::PaneRef;
use crate::command::Command;
use crate::model::PaneId;

/// What `highlight-pane` asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HighlightBinding {
    /// The pane to highlight (`-t`); the active pane when `None`.
    pub(crate) target: Option<PaneRef>,
    /// How long it pulses (`-d`), in milliseconds; the default time when
    /// `None`.
    pub(crate) duration_ms: Option<u32>,
}

impl HighlightBinding {
    /// The command that highlights `pane` as the binding asks.
    pub(crate) fn command(&self, pane: PaneId) -> Command {
        Command::HighlightPane {
            pane,
            duration_ms: self.duration_ms,
        }
    }
}
