//! The bindings that concern the whole server, and the commands they stand
//! for. None of them needs a focus, so they run with no session too.

use std::path::PathBuf;

use super::BindingTarget;
use crate::command::{Command, PaneFields, PaneScope, Requester, WindowScope};
use crate::format::Format;
use crate::model::AgentId;

/// What a command line that concerns the whole server does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ServerBinding {
    /// Reload the configuration, from this file or the default one.
    SourceFile(Option<PathBuf>),
    /// Stop the server.
    KillServer,
    /// List every session, each with this `-F` format or the default line.
    ListSessions(Option<Format>),
    /// List the windows of every session (`list-windows -a`), each with this
    /// `-F` format or the default line.
    ListWindows(Option<Format>),
    /// List the panes of every session (`list-panes -a`), each with this
    /// `-F` format or the default line.
    ListPanes(Option<Format>),
    /// List what agents did.
    ListAgentActivity {
        /// Only what this agent did (`-a`).
        agent: Option<AgentId>,
        /// Whether to list only what was denied or refused (`-d`).
        refused: bool,
    },
}

impl ServerBinding {
    /// The command this stands for when `requester` runs it.
    pub(crate) fn command(&self, requester: Requester) -> Command {
        match self {
            ServerBinding::SourceFile(path) => Command::SourceFile {
                path: path.clone(),
                requester: Some(requester),
            },
            ServerBinding::KillServer => Command::KillServer,
            ServerBinding::ListSessions(_) => Command::ListSessions,
            ServerBinding::ListWindows(_) => Command::ListWindows {
                scope: WindowScope::All,
            },
            ServerBinding::ListPanes(format) => Command::ListPanes {
                scope: PaneScope::All,
                fields: PaneFields::written_by(format.as_ref()),
            },
            ServerBinding::ListAgentActivity { agent, refused } => Command::ListAgentActivity {
                agent: *agent,
                refused: *refused,
            },
        }
    }

    /// The `-t` target it names: none has one. Every variant and field is
    /// named, so that a new one does not compile until someone decides its
    /// target.
    pub(super) fn target(&self) -> Option<BindingTarget<'_>> {
        match self {
            ServerBinding::SourceFile(_)
            | ServerBinding::KillServer
            | ServerBinding::ListSessions(_)
            | ServerBinding::ListWindows(_)
            | ServerBinding::ListPanes(_)
            | ServerBinding::ListAgentActivity { .. } => None,
        }
    }

    /// The `-F` format of a listing, if one was given.
    pub(super) fn format(&self) -> Option<&Format> {
        match self {
            ServerBinding::SourceFile(_)
            | ServerBinding::KillServer
            | ServerBinding::ListAgentActivity { .. } => None,
            ServerBinding::ListSessions(format)
            | ServerBinding::ListWindows(format)
            | ServerBinding::ListPanes(format) => format.as_ref(),
        }
    }

    /// The command name of a listing, which prints to the command line.
    pub(super) fn prints(&self) -> Option<&'static str> {
        match self {
            ServerBinding::SourceFile(_) | ServerBinding::KillServer => None,
            ServerBinding::ListSessions(_) => Some("list-sessions"),
            ServerBinding::ListWindows(_) => Some("list-windows"),
            ServerBinding::ListPanes(_) => Some("list-panes"),
            ServerBinding::ListAgentActivity { .. } => Some("list-agent-activity"),
        }
    }
}
