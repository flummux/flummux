//! The copy-mode bindings, and the commands they stand for.

use super::PaneRef;
use crate::command::{Command, Requester};
use crate::copy::CopyAction;
use crate::model::PaneId;

/// The most times one `send-keys -X -N` repeats a movement.
pub(crate) const MAX_COUNT: u32 = 65_535;

/// What a copy-mode command line does, before it is aimed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CopyBinding {
    /// `copy-mode [-eu] [-t PANE]`.
    Enter {
        /// The pane; the current one when `None`.
        target: Option<PaneRef>,
        /// Whether the view then moves a page up (`-u`).
        page_up: bool,
        /// Whether scrolling the view back to the bottom ends copy mode
        /// (`-e`).
        exit_at_bottom: bool,
    },
    /// `send-keys -X NAME [-N COUNT]`.
    Action {
        /// The copy-mode command `NAME` names.
        action: CopyAction,
        /// How many times a movement is made (`-N`).
        count: u32,
    },
}

impl CopyBinding {
    /// The command this stands for when `requester` runs it on `pane`. A
    /// copy goes to the host clipboard of an attached requester, and of no
    /// client for a command line, which picks the client to send it to as
    /// its requester.
    pub(crate) fn command(&self, requester: Requester, pane: PaneId) -> Command {
        match *self {
            CopyBinding::Enter {
                page_up,
                exit_at_bottom,
                ..
            } => Command::EnterCopyMode {
                pane,
                page_up,
                exit_at_bottom,
            },
            CopyBinding::Action { action, count } => Command::CopyModeAction {
                pane,
                action,
                count,
                clipboard: match requester {
                    Requester::Attached(client) => Some(client),
                    Requester::Cli(_) => None,
                },
            },
        }
    }

    /// Whether this is a copy, whose clipboard is a client of a session.
    pub(crate) fn copies(&self) -> bool {
        matches!(self, CopyBinding::Action { action, .. } if action.copies().is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ClientId;

    #[test]
    fn a_copy_goes_to_an_attached_requesters_clipboard_only() {
        let binding = CopyBinding::Action {
            action: CopyAction::from_name("copy-selection").unwrap(),
            count: 1,
        };
        let clipboard = |requester| match binding.command(requester, PaneId(4)) {
            Command::CopyModeAction {
                pane: PaneId(4),
                clipboard,
                ..
            } => clipboard,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            clipboard(Requester::Attached(ClientId(2))),
            Some(ClientId(2))
        );
        assert_eq!(clipboard(Requester::Cli(ClientId(3))), None);
    }
}
