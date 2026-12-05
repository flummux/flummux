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

/// Which window of a session to select.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WindowTarget {
    /// The window with this index.
    Index(u32),
    /// The window with the next higher index, wrapping to the lowest.
    Next,
    /// The window with the next lower index, wrapping to the highest.
    Previous,
    /// The window that was active before the current one.
    Last,
}

/// Which pane of a window to select.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PaneTarget {
    /// This pane, which must be in the window.
    Id(PaneId),
    /// The pane next to the active one in this direction, wrapping at the
    /// window's edges.
    Towards(Direction),
    /// The pane after the active one in layout order, wrapping.
    Next,
    /// The pane before the active one in layout order, wrapping.
    Previous,
    /// The pane that was active before the current one.
    Last,
}

/// Who is asking for a state change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Actor {
    /// A person at a terminal, or the command line, which acts as the person
    /// who owns the socket. Never restricted by policy.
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

/// Who is waiting to hear how a command went, for commands whose result
/// arrives later than the command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Requester {
    /// An attached client that pressed a key: the result shows on its screen.
    Attached(ClientId),
    /// A command-line client, which is sent the result and exits with it.
    Cli(ClientId),
}

impl Requester {
    /// The client that asked.
    #[must_use]
    pub fn client(self) -> ClientId {
        match self {
            Requester::Attached(client) | Requester::Cli(client) => client,
        }
    }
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
        /// Whether a person typed them (keys, `send-keys`), as opposed to
        /// reports the multiplexer makes on a program's behalf. Typing returns
        /// a scrolled pane to live output.
        typed: bool,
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
    /// Make another window of a session the active one.
    SelectWindow {
        /// The session whose active window changes.
        session: SessionId,
        /// The window to select.
        target: WindowTarget,
    },
    /// Make another pane of a window the active one, unzooming the window
    /// if that pane is not the active pane.
    SelectPane {
        /// The window whose active pane changes.
        window: WindowId,
        /// The pane relative targets (`Towards`, `Next`, `Previous`) start
        /// from. The window's active pane when `None`.
        origin: Option<PaneId>,
        /// The pane to select.
        target: PaneTarget,
    },
    /// Move a border of a pane, unzooming its window.
    ResizePane {
        /// The pane to resize.
        pane: PaneId,
        /// Which way to move its border.
        direction: Direction,
        /// How many cells to move it by.
        cells: u16,
    },
    /// Toggle whether a window's active pane fills the whole window.
    ZoomPane {
        /// The window to zoom or unzoom.
        window: WindowId,
    },
    /// Close a pane and hang up its process. Its window closes with its last
    /// pane, and its session with its last window.
    KillPane {
        /// The pane to close.
        pane: PaneId,
    },
    /// Move a pane out of its window into a new window of the same session.
    BreakPane {
        /// The pane to move.
        pane: PaneId,
        /// Whether the new window becomes the session's active window.
        focus: bool,
    },
    /// Move what a pane shows back into its history, or forward again. Only
    /// the view moves; the pane's program notices nothing.
    ScrollPane {
        /// The pane to scroll.
        pane: PaneId,
        /// How many lines to move back into history; negative moves towards
        /// live output.
        lines: i32,
    },
    /// Show a message on a client's bottom row until `display-time` passes
    /// or the client types a key.
    DisplayMessage {
        /// The client that shows it.
        client: ClientId,
        /// What it says.
        text: String,
    },
    /// Reload the configuration from a file. The file is read afterwards,
    /// off the state loop, and applied whole once it is loaded.
    SourceFile {
        /// The file; the one the server started with when `None`. A leading
        /// `~/` is the server's home directory.
        path: Option<PathBuf>,
        /// Who is told how the reload went; `None` when nobody is waiting
        /// for the result.
        requester: Option<Requester>,
    },
}

/// The capability a [`Command`] exercises, which the agent policy checks.
///
/// Several commands, keys and side effects can share a kind, and one command
/// can need two. The [`Display`](fmt::Display) name (`object.verb`) is how
/// `[agents]`, denials and warnings spell it; `docs/configuration.md` maps
/// commands to kinds.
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
    /// Moving a window's focus to another pane: [`Command::SelectPane`], or
    /// a focusing [`Command::SplitPane`].
    SelectPane,
    /// Moving a session's focus to another window: [`Command::SelectWindow`],
    /// or a focusing [`Command::NewWindow`].
    SelectWindow,
    /// [`Command::ResizePane`].
    ResizePane,
    /// [`Command::ZoomPane`], or the unzoom a split, resize, kill or break
    /// does in a zoomed window.
    ZoomPane,
    /// [`Command::KillPane`].
    KillPane,
    /// [`Command::BreakPane`].
    BreakPane,
    /// [`Command::ScrollPane`].
    ScrollPane,
    /// [`Command::DisplayMessage`].
    DisplayMessage,
    /// [`Command::SourceFile`].
    SourceFile,
}

impl CommandKind {
    /// Every kind, in declaration order.
    pub const ALL: [CommandKind; 16] = {
        use CommandKind::{
            AttachClient, BreakPane, DetachClient, DisplayMessage, KillPane, NewSession, NewWindow,
            ResizeClient, ResizePane, ScrollPane, SelectPane, SelectWindow, SendInput, SourceFile,
            SplitPane, ZoomPane,
        };
        [
            NewSession,
            AttachClient,
            DetachClient,
            ResizeClient,
            SendInput,
            SplitPane,
            NewWindow,
            SelectPane,
            SelectWindow,
            ResizePane,
            ZoomPane,
            KillPane,
            BreakPane,
            ScrollPane,
            DisplayMessage,
            SourceFile,
        ]
    };

    /// The kind whose [`Display`](fmt::Display) name is `name`.
    #[must_use]
    pub fn from_name(name: &str) -> Option<CommandKind> {
        CommandKind::ALL
            .into_iter()
            .find(|kind| kind.to_string() == name)
    }
}

impl fmt::Display for CommandKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            CommandKind::NewSession => "session.new",
            CommandKind::AttachClient => "client.attach",
            CommandKind::DetachClient => "client.detach",
            CommandKind::ResizeClient => "client.resize",
            CommandKind::SendInput => "pane.input",
            CommandKind::SplitPane => "pane.split",
            CommandKind::NewWindow => "window.new",
            CommandKind::SelectPane => "pane.focus",
            CommandKind::SelectWindow => "window.focus",
            CommandKind::ResizePane => "pane.resize",
            CommandKind::ZoomPane => "pane.zoom",
            CommandKind::KillPane => "pane.kill",
            CommandKind::BreakPane => "pane.break",
            CommandKind::ScrollPane => "pane.scroll",
            CommandKind::DisplayMessage => "client.message",
            CommandKind::SourceFile => "config.reload",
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
    SelectWindow,
    SelectPane,
    ResizePane,
    ZoomPane,
    KillPane,
    BreakPane,
    ScrollPane,
    DisplayMessage,
    SourceFile,
);

impl Command {
    /// The focus move this command makes besides its own change, which the
    /// actor needs permission for as well.
    #[must_use]
    pub fn focus_kind(&self) -> Option<CommandKind> {
        match self {
            Command::SplitPane { focus: true, .. } => Some(CommandKind::SelectPane),
            Command::NewWindow { focus: true, .. } | Command::BreakPane { focus: true, .. } => {
                Some(CommandKind::SelectWindow)
            }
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
        /// Its first pane.
        pane: PaneId,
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
    /// A session's active window is this one.
    WindowSelected {
        /// The selected window.
        window: WindowId,
    },
    /// A window's active pane is this one.
    PaneSelected {
        /// The selected pane.
        pane: PaneId,
    },
    /// A pane's border was moved.
    PaneResized,
    /// A window's zoom was toggled.
    ZoomToggled {
        /// Whether the window is now zoomed.
        zoomed: bool,
    },
    /// A pane was closed.
    PaneKilled,
    /// A pane was moved into a window of its own.
    PaneBroken {
        /// The new window.
        window: WindowId,
    },
    /// A pane's view was moved.
    PaneScrolled,
    /// A message was put on a client's screen.
    MessageShown,
    /// A configuration reload was queued; the result is applied when the
    /// file has been read.
    ReloadQueued,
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
    /// No window has this id.
    #[error("can't find window: {0}")]
    WindowNotFound(WindowId),
    /// The session has no window with this index.
    #[error("can't find window: {0}")]
    WindowIndexNotFound(u32),
    /// The session has no window that was active before the current one.
    #[error("no last window")]
    NoLastWindow,
    /// The window has no pane that was active before the current one.
    #[error("no last pane")]
    NoLastPane,
    /// The pane has too few cells to split.
    #[error("pane {0} is too small to split")]
    PaneTooSmall(PaneId),
    /// `break-pane` on a window's only pane.
    #[error("can't break with only one pane")]
    OnlyPane,
    /// The pane's input backlog has no room for the write.
    #[error("pane {0} is busy")]
    PaneBusy(PaneId),
    /// `source-file` named no file and the server has none of its own.
    #[error("no config file to reload")]
    NoConfigFile,
    /// `source-file` named a path that is not absolute.
    #[error("source-file needs an absolute path: {}", .0.display())]
    RelativeConfigPath(PathBuf),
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
                    typed: true,
                },
                CommandKind::SendInput,
            ),
            (split(true), CommandKind::SplitPane),
            (new_window(true), CommandKind::NewWindow),
            (
                Command::SelectWindow {
                    session: SessionId(0),
                    target: WindowTarget::Next,
                },
                CommandKind::SelectWindow,
            ),
            (
                Command::SelectPane {
                    window: WindowId(0),
                    origin: None,
                    target: PaneTarget::Last,
                },
                CommandKind::SelectPane,
            ),
            (
                Command::ResizePane {
                    pane: PaneId(0),
                    direction: Direction::Left,
                    cells: 1,
                },
                CommandKind::ResizePane,
            ),
            (
                Command::ZoomPane {
                    window: WindowId(0),
                },
                CommandKind::ZoomPane,
            ),
            (Command::KillPane { pane: PaneId(0) }, CommandKind::KillPane),
            (break_pane(true), CommandKind::BreakPane),
            (
                Command::ScrollPane {
                    pane: PaneId(0),
                    lines: 3,
                },
                CommandKind::ScrollPane,
            ),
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

    #[test]
    fn kind_of_message_and_reload_commands() {
        let message = Command::DisplayMessage {
            client: ClientId(1),
            text: String::new(),
        };
        assert_eq!(message.kind(), CommandKind::DisplayMessage);
        let reload = Command::SourceFile {
            path: None,
            requester: None,
        };
        assert_eq!(reload.kind(), CommandKind::SourceFile);
    }

    fn break_pane(focus: bool) -> Command {
        Command::BreakPane {
            pane: PaneId(0),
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
        assert_eq!(
            break_pane(true).focus_kind(),
            Some(CommandKind::SelectWindow)
        );
        assert_eq!(break_pane(false).focus_kind(), None);
        assert_eq!(split(false).focus_kind(), None);
        assert_eq!(new_window(false).focus_kind(), None);
        let input = Command::SendInput {
            pane: PaneId(0),
            bytes: Vec::new(),
            typed: true,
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
        assert_eq!(
            CommandError::WindowNotFound(WindowId(3)).to_string(),
            "can't find window: @3"
        );
        assert_eq!(
            CommandError::WindowIndexNotFound(3).to_string(),
            "can't find window: 3"
        );
        assert_eq!(
            CommandError::OnlyPane.to_string(),
            "can't break with only one pane"
        );
        assert_eq!(CommandError::NoLastWindow.to_string(), "no last window");
        assert_eq!(CommandError::NoLastPane.to_string(), "no last pane");
    }
}
