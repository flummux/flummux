//! The copy-mode bindings, and what they do.

use super::{BindingAction, PaneRef};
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
    /// `send-keys -X [-N COUNT] [-t PANE] NAME`.
    Action {
        /// The pane; the current one when `None`.
        target: Option<PaneRef>,
        /// The copy-mode command `NAME` names.
        action: CopyAction,
        /// How many times a movement is made (`-N`).
        count: u32,
    },
    /// `send-keys -X [-N COUNT] [-t PANE] search-*`.
    Search {
        /// The pane; the current one when `None`.
        target: Option<PaneRef>,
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
    /// What this does when `requester` runs it on `pane`: a command, or a
    /// question for a search that has no pattern. A copy goes to the host
    /// clipboard of an attached requester, and of no client for a command
    /// line, which picks the client to send it to as its requester.
    pub(crate) fn action(&self, requester: Requester, pane: PaneId) -> BindingAction {
        BindingAction::Run(match *self {
            CopyBinding::Enter {
                page_up,
                exit_at_bottom,
                ..
            } => Command::EnterCopyMode {
                pane,
                page_up,
                exit_at_bottom,
            },
            CopyBinding::Action { action, count, .. } => Command::CopyModeAction {
                pane,
                action,
                count,
                clipboard: match requester {
                    Requester::Attached(client) => Some(client),
                    Requester::Cli(_) => None,
                },
            },
            CopyBinding::Search {
                ref search, count, ..
            } => Command::CopyModeSearch {
                pane,
                search: match *search {
                    SearchBinding::New {
                        text: Some(ref text),
                        direction,
                    } => CopySearch::New {
                        text: text.clone(),
                        direction,
                    },
                    SearchBinding::New {
                        text: None,
                        direction,
                    } => {
                        return BindingAction::Search(Searching {
                            pane,
                            direction,
                            count,
                        });
                    }
                    SearchBinding::Again => CopySearch::Again,
                    SearchBinding::Reverse => CopySearch::Reverse,
                },
                count,
            },
        })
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

    /// Runs `search` on `%4`, `count` times.
    fn searches(search: CopySearch, count: u32) -> BindingAction {
        BindingAction::Run(Command::CopyModeSearch {
            pane: PaneId(4),
            search,
            count,
        })
    }

    #[test]
    fn a_search_without_text_asks_and_one_with_text_runs() {
        let asking = CopyBinding::Search {
            target: None,
            search: SearchBinding::New {
                text: None,
                direction: SearchDirection::Down,
            },
            count: 2,
        };
        assert_eq!(
            asking.action(Requester::Attached(ClientId(1)), PaneId(4)),
            BindingAction::Search(Searching {
                pane: PaneId(4),
                direction: SearchDirection::Down,
                count: 2,
            })
        );
        let text = SearchText::new("foo").unwrap();
        let typed = CopyBinding::Search {
            target: None,
            search: SearchBinding::New {
                text: Some(text.clone()),
                direction: SearchDirection::Up,
            },
            count: 2,
        };
        assert_eq!(
            typed.action(Requester::Cli(ClientId(1)), PaneId(4)),
            searches(
                CopySearch::New {
                    text,
                    direction: SearchDirection::Up,
                },
                2,
            )
        );
        let again = CopyBinding::Search {
            target: None,
            search: SearchBinding::Again,
            count: 1,
        };
        assert_eq!(
            again.action(Requester::Attached(ClientId(1)), PaneId(4)),
            searches(CopySearch::Again, 1)
        );
    }

    #[test]
    fn a_copy_goes_to_an_attached_requesters_clipboard_only() {
        let binding = CopyBinding::Action {
            target: None,
            action: CopyAction::from_name("copy-selection").unwrap(),
            count: 1,
        };
        let clipboard = |requester| match binding.action(requester, PaneId(4)) {
            BindingAction::Run(Command::CopyModeAction {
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
