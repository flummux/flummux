//! The vocabulary of state changes: who asks ([`Actor`]), what they ask
//! ([`Command`]) and what comes back ([`Outcome`] or [`CommandError`]).

use std::fmt;
use std::path::PathBuf;

use flummux_protocol::Size;

use crate::model::{AgentId, ClientId, PaneId, SessionId};
use crate::policy::Denied;
use crate::pty::SpawnError;

/// How a split arranges its two panes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Axis {
    /// Side by side, divided by a vertical separator (tmux `split-window -h`).
    LeftRight,
    /// One above the other, divided by a horizontal separator.
    TopBottom,
}

/// A direction to move in from a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    /// Towards the top of the window.
    Up,
    /// Towards the bottom of the window.
    Down,
    /// Towards the left edge of the window.
    Left,
    /// Towards the right edge of the window.
    Right,
}

impl Direction {
    /// The axis along which this direction moves.
    #[must_use]
    pub fn axis(self) -> Axis {
        match self {
            Self::Left | Self::Right => Axis::LeftRight,
            Self::Up | Self::Down => Axis::TopBottom,
        }
    }
}

/// Who is asking for a state change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Actor {
    /// A person at a terminal. Never restricted by policy.
    Human {
        /// The client they are using.
        client: ClientId,
    },
    /// An MCP agent, subject to policy.
    Agent {
        /// The agent's connection.
        id: AgentId,
        /// The pane the agent runs in, if it was started from one.
        origin_pane: Option<PaneId>,
    },
}

/// A state change request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Create a session running `command`.
    NewSession {
        /// The session's name; generated when `None`.
        name: Option<String>,
        /// The program and arguments; the user's shell when `None`.
        command: Option<Vec<String>>,
        /// The working directory; the server's when `None`.
        cwd: Option<PathBuf>,
        /// The initial pane size.
        size: Size,
    },
    /// Show a session on a client.
    AttachClient {
        /// The client to attach.
        client: ClientId,
        /// The session name; the most recent session when `None`.
        target: Option<String>,
    },
    /// Stop showing a session on a client.
    DetachClient {
        /// The client to detach.
        client: ClientId,
    },
    /// Tell the server a client's terminal changed size.
    ResizeClient {
        /// The client that resized.
        client: ClientId,
        /// Its new size.
        size: Size,
    },
    /// Type bytes into a pane.
    SendInput {
        /// The pane to type into.
        pane: PaneId,
        /// The bytes to send.
        bytes: Vec<u8>,
    },
}

/// The kind of a [`Command`], used by policy and config.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CommandKind {
    /// [`Command::NewSession`].
    NewSession,
    /// [`Command::AttachClient`].
    AttachClient,
    /// [`Command::DetachClient`].
    DetachClient,
    /// [`Command::ResizeClient`].
    ResizeClient,
    /// [`Command::SendInput`].
    SendInput,
}

impl fmt::Display for CommandKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            CommandKind::NewSession => "new-session",
            CommandKind::AttachClient => "attach-client",
            CommandKind::DetachClient => "detach-client",
            CommandKind::ResizeClient => "resize-client",
            CommandKind::SendInput => "send-input",
        })
    }
}

impl Command {
    /// The kind of this command.
    #[must_use]
    pub fn kind(&self) -> CommandKind {
        match self {
            Command::NewSession { .. } => CommandKind::NewSession,
            Command::AttachClient { .. } => CommandKind::AttachClient,
            Command::DetachClient { .. } => CommandKind::DetachClient,
            Command::ResizeClient { .. } => CommandKind::ResizeClient,
            Command::SendInput { .. } => CommandKind::SendInput,
        }
    }
}

/// What a successful command did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// A session was created.
    SessionCreated {
        /// Its id.
        session: SessionId,
        /// Its name.
        name: String,
    },
    /// A client now shows a session.
    Attached {
        /// The session's id.
        session: SessionId,
        /// The session's name.
        name: String,
    },
    /// A client was detached.
    Detached,
    /// A client's size was recorded.
    Resized,
    /// Input was queued for the pane.
    InputSent,
}

/// Why a command failed. Messages are user-facing.
#[derive(Debug, thiserror::Error)]
pub enum CommandError {
    /// Policy refused the actor.
    #[error("{} denied: {}", .0.kind, .0.reason)]
    Denied(Denied),
    /// A session with this name exists.
    #[error("duplicate session: {0}")]
    DuplicateSession(String),
    /// The requested name cannot be used.
    #[error("invalid session name: {0:?}")]
    InvalidSessionName(String),
    /// There is nothing to attach to.
    #[error("no sessions")]
    NoSessions,
    /// No session has this name.
    #[error("can't find session: {0}")]
    SessionNotFound(String),
    /// No client has this id.
    #[error("can't find client: {0}")]
    ClientNotFound(ClientId),
    /// No pane has this id.
    #[error("can't find pane: {0}")]
    PaneNotFound(PaneId),
    /// The pane's input queue is full.
    #[error("pane {0} is busy")]
    PaneBusy(PaneId),
    /// The pane's process could not start.
    #[error(transparent)]
    Spawn(#[from] SpawnError),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_matches_variant() {
        let size = Size::new(80, 24);
        let client = ClientId(1);
        let cases = [
            (
                Command::NewSession {
                    name: None,
                    command: None,
                    cwd: None,
                    size,
                },
                CommandKind::NewSession,
            ),
            (
                Command::AttachClient {
                    client,
                    target: None,
                },
                CommandKind::AttachClient,
            ),
            (Command::DetachClient { client }, CommandKind::DetachClient),
            (
                Command::ResizeClient { client, size },
                CommandKind::ResizeClient,
            ),
            (
                Command::SendInput {
                    pane: PaneId(0),
                    bytes: Vec::new(),
                },
                CommandKind::SendInput,
            ),
        ];
        for (command, kind) in cases {
            assert_eq!(command.kind(), kind);
        }
    }
}
