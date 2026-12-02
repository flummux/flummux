//! The vocabulary of state changes: who asks ([`Actor`]), what they ask
//! ([`Command`]) and what comes back ([`Outcome`] or [`CommandError`]).

use std::fmt;
use std::path::PathBuf;

use flummux_protocol::Size;

use crate::model::{AgentId, ClientId, PaneId, SessionId, WindowId};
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
    /// Split a pane in two, starting a new pane right of or below it.
    SplitPane {
        /// The pane to split.
        pane: PaneId,
        /// How the two panes are arranged.
        axis: Axis,
        /// The program and arguments; the default command when `None`.
        command: Option<Vec<String>>,
        /// The working directory; the session's when `None`.
        cwd: Option<PathBuf>,
        /// Whether the new pane becomes the window's active pane.
        focus: bool,
    },
    /// Open a window in a session, with one new pane.
    NewWindow {
        /// The session to open it in.
        session: SessionId,
        /// The program and arguments; the default command when `None`.
        command: Option<Vec<String>>,
        /// The working directory; the session's when `None`.
        cwd: Option<PathBuf>,
        /// Whether the new window becomes the session's active window.
        focus: bool,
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
    /// [`Command::SplitPane`].
    SplitPane,
    /// [`Command::NewWindow`].
    NewWindow,
    /// Moving a window's focus to another pane.
    SelectPane,
    /// Moving a session's focus to another window.
    SelectWindow,
}

impl fmt::Display for CommandKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            CommandKind::NewSession => "new-session",
            CommandKind::AttachClient => "attach-client",
            CommandKind::DetachClient => "detach-client",
            CommandKind::ResizeClient => "resize-client",
            CommandKind::SendInput => "send-input",
            CommandKind::SplitPane => "split-window",
            CommandKind::NewWindow => "new-window",
            CommandKind::SelectPane => "select-pane",
            CommandKind::SelectWindow => "select-window",
        })
    }
}

/// Defines [`Command::kind`], mapping each listed variant to the
/// [`CommandKind`] of the same name.
macro_rules! kind_by_name {
    ($($variant:ident),* $(,)?) => {
        impl Command {
            /// The kind of this command.
            #[must_use]
            pub fn kind(&self) -> CommandKind {
                match self {
                    $(Command::$variant { .. } => CommandKind::$variant,)*
                }
            }
        }
    };
}

kind_by_name!(
    NewSession,
    AttachClient,
    DetachClient,
    ResizeClient,
    SendInput,
    SplitPane,
    NewWindow,
);

impl Command {
    /// The focus move this command makes besides its own change, which the
    /// actor needs permission for as well.
    #[must_use]
    pub fn focus_kind(&self) -> Option<CommandKind> {
        match self {
            Command::SplitPane { focus: true, .. } => Some(CommandKind::SelectPane),
            Command::NewWindow { focus: true, .. } => Some(CommandKind::SelectWindow),
            _ => None,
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
    /// A pane was split.
    PaneCreated {
        /// The new pane.
        pane: PaneId,
    },
    /// A window was opened.
    WindowCreated {
        /// The new window.
        window: WindowId,
        /// Its pane.
        pane: PaneId,
    },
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
    /// No session has this id.
    #[error("can't find session: {0}")]
    UnknownSession(SessionId),
    /// The pane has too few cells to split.
    #[error("pane {0} is too small to split")]
    PaneTooSmall(PaneId),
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
            (split(true), CommandKind::SplitPane),
            (new_window(true), CommandKind::NewWindow),
        ];
        for (command, kind) in cases {
            assert_eq!(command.kind(), kind);
        }
    }

    fn split(focus: bool) -> Command {
        Command::SplitPane {
            pane: PaneId(0),
            axis: Axis::LeftRight,
            command: None,
            cwd: None,
            focus,
        }
    }

    fn new_window(focus: bool) -> Command {
        Command::NewWindow {
            session: SessionId(0),
            command: None,
            cwd: None,
            focus,
        }
    }

    #[test]
    fn focus_kind_only_for_focusing_splits_and_windows() {
        assert_eq!(split(true).focus_kind(), Some(CommandKind::SelectPane));
        assert_eq!(
            new_window(true).focus_kind(),
            Some(CommandKind::SelectWindow)
        );
        assert_eq!(split(false).focus_kind(), None);
        assert_eq!(new_window(false).focus_kind(), None);
        let input = Command::SendInput {
            pane: PaneId(0),
            bytes: Vec::new(),
        };
        assert_eq!(input.focus_kind(), None);
    }

    #[test]
    fn new_errors_read_like_tmux() {
        assert_eq!(
            CommandError::UnknownSession(SessionId(9)).to_string(),
            "can't find session: $9"
        );
        assert_eq!(
            CommandError::PaneTooSmall(PaneId(2)).to_string(),
            "pane %2 is too small to split"
        );
    }
}
