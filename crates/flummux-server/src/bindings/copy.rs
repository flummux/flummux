//! The copy-mode bindings, and the commands they stand for.

use super::PaneRef;
use crate::command::{Command, Requester};
use crate::copy::{CopyAction, CopySearch, SearchDirection, SearchText};
use crate::floating::Searching;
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
    /// `send-keys -X [-N COUNT] NAME`.
    Action {
        /// The copy-mode command `NAME` names.
        action: CopyAction,
        /// How many times a movement is made (`-N`).
        count: u32,
    },
    /// `send-keys -X [-N COUNT] search-*`.
    Search {
        /// The search the name and its pattern ask for.
        search: SearchBinding,
        /// How many times to search, each from the match before (`-N`).
        count: u32,
    },
}

/// A search a copy-mode command line asks for: a [`CopySearch`] whose new
/// search may still need its text typed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SearchBinding {
    /// `search-forward` or `search-backward`, and their `-text` names.
    New {
        /// The pattern given; `None` asks the person for one.
        text: Option<SearchText>,
        /// Which way to go.
        direction: SearchDirection,
    },
    /// `search-again`.
    Again,
    /// `search-reverse`.
    Reverse,
}

impl CopyBinding {
    /// The command this stands for when `requester` runs it on `pane`. A
    /// copy goes to the host clipboard of an attached requester, and of no
    /// client for a command line, which picks the client to send it to as
    /// its requester. `None` for a search that has no pattern, which only a
    /// key can ask for ([`CopyBinding::prompt`]).
    pub(crate) fn command(&self, requester: Requester, pane: PaneId) -> Option<Command> {
        Some(match *self {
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
            CopyBinding::Search { ref search, count } => Command::CopyModeSearch {
                pane,
                search: match search {
                    SearchBinding::New {
                        text: Some(text),
                        direction,
                    } => CopySearch::New {
                        text: text.clone(),
                        direction: *direction,
                    },
                    SearchBinding::New { text: None, .. } => return None,
                    SearchBinding::Again => CopySearch::Again,
                    SearchBinding::Reverse => CopySearch::Reverse,
                },
                count,
            },
        })
    }

    /// What a search with no pattern asks the person for, when it is run on
    /// `pane`; `None` for any other copy-mode command.
    pub(crate) fn prompt(&self, pane: PaneId) -> Option<Searching> {
        match *self {
            CopyBinding::Search {
                search:
                    SearchBinding::New {
                        text: None,
                        direction,
                    },
                count,
            } => Some(Searching {
                pane,
                direction,
                count,
            }),
            _ => None,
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
    use crate::copy::{CopySearch, SearchDirection, SearchText};
    use crate::model::ClientId;

    #[test]
    fn a_search_without_text_asks_and_one_with_text_runs() {
        let asking = CopyBinding::Search {
            search: SearchBinding::New {
                text: None,
                direction: SearchDirection::Down,
            },
            count: 2,
        };
        assert_eq!(
            asking.command(Requester::Attached(ClientId(1)), PaneId(4)),
            None
        );
        assert_eq!(
            asking.prompt(PaneId(4)),
            Some(Searching {
                pane: PaneId(4),
                direction: SearchDirection::Down,
                count: 2,
            })
        );
        let text = SearchText::new("foo").unwrap();
        let typed = CopyBinding::Search {
            search: SearchBinding::New {
                text: Some(text.clone()),
                direction: SearchDirection::Up,
            },
            count: 2,
        };
        assert_eq!(
            typed.command(Requester::Cli(ClientId(1)), PaneId(4)),
            Some(Command::CopyModeSearch {
                pane: PaneId(4),
                search: CopySearch::New {
                    text,
                    direction: SearchDirection::Up,
                },
                count: 2,
            })
        );
        assert_eq!(typed.prompt(PaneId(4)), None);
        let again = CopyBinding::Search {
            search: SearchBinding::Again,
            count: 1,
        };
        assert_eq!(
            again.command(Requester::Attached(ClientId(1)), PaneId(4)),
            Some(Command::CopyModeSearch {
                pane: PaneId(4),
                search: CopySearch::Again,
                count: 1,
            })
        );
        assert_eq!(again.prompt(PaneId(4)), None);
    }

    #[test]
    fn a_copy_goes_to_an_attached_requesters_clipboard_only() {
        let binding = CopyBinding::Action {
            action: CopyAction::from_name("copy-selection").unwrap(),
            count: 1,
        };
        let clipboard = |requester| match binding.command(requester, PaneId(4)) {
            Some(Command::CopyModeAction {
                pane: PaneId(4),
                clipboard,
                ..
            }) => clipboard,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            clipboard(Requester::Attached(ClientId(2))),
            Some(ClientId(2))
        );
        assert_eq!(clipboard(Requester::Cli(ClientId(3))), None);
    }
}
