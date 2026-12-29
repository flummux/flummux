//! The vocabulary of commands, which change or read the state: who asks
//! ([`Actor`]), what they ask ([`Command`]) and what comes back ([`Outcome`]
//! or [`CommandError`]).

use std::path::PathBuf;

use flummux_protocol::{ReportedState, Size};

use crate::copy::{AtCell, CopyAction, CopySearch};
use crate::model::{AgentId, ClientId, PaneId, SessionId, WindowId};
use crate::start_dir::StartDir;

pub use arrange::{LayoutChoice, Preset};
pub(crate) use checks::{Check, Subject};
pub use display::DisplayText;
pub(crate) use display::Shown;
pub use kind::CommandKind;
pub use message::MessageOverrides;
pub(crate) use message::Named;
pub(crate) use outcome::MAX_OUTPUT_BYTES;
pub use outcome::{Ask, CommandError, Outcome};
pub use question::{Choice, QuestionText};
pub(crate) use question::{QuestionError, check_question_id, question_lasts, question_wait};
pub use rows::{ActivityRow, AgentRow, BufferRow, PaneFields, PaneRow, SessionRow, WindowRow};
pub(crate) use rows::{InSession, dropped_line};
pub use target::CommandTarget;
pub use tree::TreeOptions;
#[cfg(test)]
pub(crate) use tree::tree_options;
pub use wait::{ExitWatch, WaitFor, WaitPattern};

mod arrange;
mod checks;
mod display;
mod kind;
mod message;
mod outcome;
mod question;
mod rows;
mod target;
mod tree;
mod wait;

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

    /// The other direction along the same axis.
    #[must_use]
    pub fn opposite(self) -> Direction {
        match self {
            Self::Up => Self::Down,
            Self::Down => Self::Up,
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

/// Which window of a session to select.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WindowTarget {
    /// This window, which must be in the session.
    Id(WindowId),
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

/// Which windows `list-windows` lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowScope {
    /// The windows of this session.
    Session(SessionId),
    /// Every session's windows.
    All,
}

/// Which panes `list-panes` lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneScope {
    /// The panes of this window.
    Window(WindowId),
    /// The panes of every window of this session.
    Session(SessionId),
    /// Every pane.
    All,
    /// This pane alone.
    Pane(PaneId),
}

/// One end of the lines `capture-pane` reads, in tmux's numbering: 0 is the
/// screen's first row, and negative numbers reach back into history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineBound {
    /// This line, kept within the history and the screen.
    At(i32),
    /// The oldest line of history for the start, the screen's last row for
    /// the end (`-` in tmux's `-S` and `-E`).
    Edge,
}

/// The lines `capture-pane` reads, both ends included. If the end is above
/// the start, the two swap. The default is the screen: `At(0)` to `Edge`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptureRange {
    /// The first line.
    pub start: LineBound,
    /// The last line.
    pub end: LineBound,
}

impl Default for CaptureRange {
    fn default() -> CaptureRange {
        CaptureRange {
            start: LineBound::At(0),
            end: LineBound::Edge,
        }
    }
}

/// Which paste buffer a name found when a person was asked about a command
/// on it, or that it found none. Only the server makes one; a command
/// carrying one is refused if the name finds another buffer, or one where
/// there was none, by the time it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BufferPin(pub(crate) Option<u64>);

/// Who is asking for a state change or a read.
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

impl Actor {
    /// The agent this actor is, or `None` for a person.
    pub(crate) fn agent(&self) -> Option<AgentId> {
        match self {
            Actor::Agent { id, .. } => Some(*id),
            Actor::Human { .. } => None,
        }
    }

    /// The pane this actor was started in, if it is an agent started inside
    /// one. The pane may have closed since.
    pub(crate) fn origin_pane(&self) -> Option<PaneId> {
        match self {
            Actor::Agent { origin_pane, .. } => *origin_pane,
            Actor::Human { .. } => None,
        }
    }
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

/// A state change request, or a read of the state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Create a session running `command`.
    NewSession {
        /// The session's name; generated when `None`.
        name: Option<String>,
        /// The program and arguments; the user's shell when `None`.
        command: Option<Vec<String>>,
        /// Where the first pane starts, and the directory the session
        /// remembers for later ones.
        cwd: StartDir,
        /// The initial pane size.
        size: Size,
    },
    /// Show a session on a client.
    AttachClient {
        /// The client to attach.
        client: ClientId,
        /// The session.
        session: SessionId,
    },
    /// Stop showing a session on a client.
    DetachClient {
        /// The client to detach.
        client: ClientId,
        /// The session it is detached from, when the command names one. If a
        /// person was asked to confirm it, it is refused when the client shows
        /// another session by then. `None` for a detach from whatever the
        /// client shows.
        from: Option<SessionId>,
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
        /// Its index, which no window of the session may have; the lowest
        /// free one when `None`.
        index: Option<u32>,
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
        /// The pane of it to make active when this zooms it; the active
        /// pane when `None`. Unzooming leaves the active pane alone.
        pane: Option<PaneId>,
    },
    /// Arrange the panes of a window as a preset layout, unzooming it. A
    /// window of one pane is left as it is.
    SelectLayout {
        /// The window to arrange.
        window: WindowId,
        /// Which layout.
        choice: LayoutChoice,
    },
    /// Exchange the places of two panes of one window, unzooming it. A pane
    /// swapped with itself only unzooms its window, whatever `focus` says.
    SwapPane {
        /// The pane that becomes the active one when `focus`: tmux's `-t`.
        pane: PaneId,
        /// The pane that changes places with it: tmux's `-s`.
        with: PaneId,
        /// Whether `pane` becomes the window's active pane.
        focus: bool,
    },
    /// Move every pane of a window one place along the layout order,
    /// unzooming it. The pane that arrives in the active pane's place becomes
    /// the active pane.
    RotateWindow {
        /// The window to rotate.
        window: WindowId,
        /// Whether each pane moves one place on (`true`), the last to the
        /// first place, or one place back, the first to the last place.
        down: bool,
    },
    /// Close a pane and hang up its process. Its window closes with its last
    /// pane, and its session with its last window.
    KillPane {
        /// The pane to close.
        pane: PaneId,
    },
    /// Move a pane out of its window into a new window. A window's only pane
    /// takes its window along instead, to a free index of the session `to`.
    BreakPane {
        /// The pane to move.
        pane: PaneId,
        /// The session the pane's window is then in. `None` is the pane's own.
        to: Option<SessionId>,
        /// Whether that window becomes the session's active window.
        focus: bool,
    },
    /// Move a pane beside another, in its own window or any other, splitting
    /// that one: tmux `join-pane` and `move-pane`. The pane's window closes
    /// if it was its last pane.
    JoinPane {
        /// The pane to move.
        pane: PaneId,
        /// The pane it is put beside, which is split.
        beside: PaneId,
        /// How the two are arranged: the moved pane goes right of or below
        /// `beside`.
        axis: Axis,
        /// Whether the moved pane becomes its window's active pane and that
        /// window its session's active window.
        focus: bool,
    },
    /// Start a new process in a pane: one whose process has exited, or, with
    /// `kill`, one whose process runs, hanging that process up first. The
    /// pane keeps its id, size and place, and gets a fresh screen.
    RespawnPane {
        /// The pane to start the process in.
        pane: PaneId,
        /// Whether a process that still runs is hung up first, rather than
        /// the respawn refused.
        kill: bool,
        /// The program and arguments, as run; the pane's last when `None`.
        command: Option<Vec<String>>,
        /// The working directory; the pane's last when `None`.
        cwd: Option<PathBuf>,
    },
    /// Pulse a pane's border to draw the eye to it. Nothing else changes: no
    /// focus, zoom, window or content.
    HighlightPane {
        /// The pane to highlight.
        pane: PaneId,
        /// How long it pulses, in milliseconds; the default time when
        /// `None`.
        duration_ms: Option<u32>,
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
    /// Show a client a message, in a box over its panes or on a line, as
    /// `[options.message]` says where `overrides` does not.
    DisplayMessage {
        /// The client that shows it.
        client: ClientId,
        /// What it says.
        text: DisplayText,
        /// How it is shown, where that is not as configured.
        overrides: MessageOverrides,
    },
    /// Show the number of each pane on show over it on a client's screen,
    /// until `display-panes-time` passes or the client types a key. A single
    /// digit typed picks the pane with that number.
    DisplayPanes {
        /// The client that shows them.
        client: ClientId,
    },
    /// Opens `choose-tree`'s tree on `client`, over its whole screen.
    ChooseTree {
        /// The client that shows it.
        client: ClientId,
        /// How it opens and what choosing does.
        options: TreeOptions,
    },
    /// Reload the configuration from a file. The file is read afterwards,
    /// off the state loop, and applied whole once it is loaded.
    SourceFile {
        /// The file, where a leading `~/` is the server's home directory;
        /// `None` means the server's own config file: the one `-f` named,
        /// else the first default location that has one.
        path: Option<PathBuf>,
        /// Who is told how the reload went; `None` when nobody is waiting
        /// for the result.
        requester: Option<Requester>,
    },
    /// Close a session, hanging up every pane's process and detaching its
    /// clients, as its last pane's exit does.
    KillSession {
        /// The session to close.
        session: SessionId,
    },
    /// Close a window, hanging up every pane's process, as its last pane's
    /// exit does. Its session closes with its last window.
    KillWindow {
        /// The window to close.
        window: WindowId,
    },
    /// Give a session a new name, which follows the rules of a name given to
    /// `new-session -s`.
    RenameSession {
        /// The session to rename.
        session: SessionId,
        /// Its new name.
        name: String,
    },
    /// Set or unset an option a session holds of its own.
    SetOption {
        /// The session whose option it is.
        session: SessionId,
        /// The option's name: a user option's with its `@`, or
        /// `destroy-unattached`.
        name: String,
        /// Its new value, kept as given; `None` unsets it.
        value: Option<String>,
    },
    /// Give a window a new name, which follows the rules a session name
    /// does except that it may hold `:` and `.` and need not be unique.
    RenameWindow {
        /// The window to rename.
        window: WindowId,
        /// Its new name.
        name: String,
    },
    /// Stop the server: detach every attached client, hang up every pane's
    /// process and answer every reply still owed, as a SIGTERM does.
    KillServer,
    /// Look up the next key a client types in a key table: `prefix`, `root`
    /// or one declared under `[key-tables]`.
    SwitchClient {
        /// The client whose next key is looked up in `table`.
        client: ClientId,
        /// The name of the key table.
        table: String,
    },
    /// Ask a person a question in a box on the attached client used most
    /// recently.
    PromptUser(QuestionText),
    /// Say what the agent that runs this is doing, for its origin pane.
    ReportState {
        /// What it is doing.
        state: ReportedState,
    },

    /// List every session, by name.
    ListSessions,
    /// List what agents did, oldest first, as far as it is kept.
    ListAgentActivity {
        /// Only what this agent did; what every one did when `None`.
        agent: Option<AgentId>,
        /// Whether to list only what was denied or refused.
        refused: bool,
    },
    /// List windows, ordered by session name, then by index.
    ListWindows {
        /// Which windows.
        scope: WindowScope,
    },
    /// List panes, ordered by session name, then by window index, then in
    /// the window's layout order.
    ListPanes {
        /// Which panes.
        scope: PaneScope,
        /// Which costly fields to fill in.
        fields: PaneFields,
    },
    /// Check that a session exists.
    HasSession {
        /// The session.
        session: SessionId,
    },

    /// Read the text of a range of a pane's lines.
    CapturePane {
        /// The pane to read.
        pane: PaneId,
        /// Which lines.
        range: CaptureRange,
        /// Whether to write colours and attributes as escape sequences.
        escapes: bool,
    },
    /// Wait for a pane's output; judged as reading it.
    WaitPane {
        /// The pane to watch.
        pane: PaneId,
        /// What ends the wait, and where the text it reads starts.
        until: WaitFor,
    },

    /// Write a paste buffer, making it the newest. Empty text changes
    /// nothing.
    SetBuffer {
        /// The buffer to replace or create; a new automatic buffer when
        /// `None`, or with `append` the newest automatic buffer.
        name: Option<String>,
        /// The text to write.
        text: String,
        /// Whether to add `text` to the end of the buffer instead of
        /// replacing it.
        append: bool,
        /// The client whose host clipboard is also given the buffer's text,
        /// unless `set-clipboard` is `off`.
        clipboard: Option<ClientId>,
        /// For an append to a clipboard that a person is asked to confirm,
        /// the buffer's text before the append as the person is shown it,
        /// empty when there is no such buffer: the append is refused if the
        /// buffer holds anything else when it runs. `None` for any other
        /// write.
        shown: Option<String>,
        /// For a write to an existing buffer that a person is asked to
        /// confirm, the buffer it writes as it was then. `None` for a write
        /// nobody is asked about, and for a new automatic buffer.
        pin: Option<BufferPin>,
    },
    /// Give a paste buffer a new name, replacing any buffer that has it.
    RenameBuffer {
        /// The buffer to rename; the newest automatic buffer when `None`.
        name: Option<String>,
        /// Its new name.
        new_name: String,
        /// For a rename a person is asked to confirm, the buffer it renames
        /// and the buffer called `new_name`, which it replaces, as they were
        /// then. `None` for a rename nobody is asked about.
        pin: Option<[BufferPin; 2]>,
    },
    /// Delete a paste buffer.
    DeleteBuffer {
        /// The buffer to delete; the newest automatic buffer when `None`.
        name: Option<String>,
        /// For a delete a person is asked to confirm, the buffer it deletes
        /// as it was then. `None` for a delete nobody is asked about.
        pin: Option<BufferPin>,
    },
    /// List the paste buffers, newest first.
    ListBuffers,
    /// Type a paste buffer into a pane, as typing does: a busy pane refuses
    /// all of it. With no buffer named and none to paste, nothing happens.
    PasteBuffer {
        /// The pane to type into.
        pane: PaneId,
        /// The buffer to paste; the newest automatic buffer when `None`.
        name: Option<String>,
        /// Whether to delete the buffer once it is pasted.
        delete: bool,
        /// Whether to wrap the paste in bracketed paste markers when the
        /// pane's program has bracketed paste mode on.
        bracket: bool,
        /// What each linefeed of the text is typed as.
        separator: String,
        /// Whether the text's control characters are typed as they are
        /// (`-S`), rather than made visible.
        raw: bool,
        /// For a paste a person is asked to confirm, the text it types as
        /// the person is shown it, empty when there is nothing to paste: the
        /// paste is refused if its buffer holds anything else when it runs.
        /// `None` for a paste nobody is asked about.
        shown: Option<String>,
        /// For a paste a person is asked to confirm, the buffer it types,
        /// and with `delete` deletes, as it was then. `None` for a paste
        /// nobody is asked about.
        pin: Option<BufferPin>,
    },
    /// Put a pane in copy mode, or page up in one already in it.
    EnterCopyMode {
        /// The pane.
        pane: PaneId,
        /// Whether to move the view a page up once in copy mode.
        page_up: bool,
        /// Whether scrolling the view back down to the bottom ends copy
        /// mode.
        exit_at_bottom: bool,
    },
    /// Run a copy-mode command on a pane in copy mode.
    CopyModeAction {
        /// The pane.
        pane: PaneId,
        /// The command.
        action: CopyAction,
        /// How many times a movement repeats; other commands run once.
        count: u32,
        /// The client whose host clipboard a copy also goes to.
        clipboard: Option<ClientId>,
    },
    /// Run a copy-mode step at a cell of a pane's view, as the mouse does:
    /// move the copy-mode cursor there, then do what `then` says.
    CopyModeAt {
        /// The pane, in copy mode.
        pane: PaneId,
        /// The cell's column, from the view's left edge.
        col: u16,
        /// The cell's row, from the view's top; a row past the view's
        /// last counts as its last.
        row: u16,
        /// What to do once the cursor is on the cell.
        then: AtCell,
    },
    /// Search the copy of a pane in copy mode.
    CopyModeSearch {
        /// The pane.
        pane: PaneId,
        /// The search: a new one, or the pane's last one again.
        search: CopySearch,
        /// How many times to search, each from the match before.
        count: u32,
    },
}

impl Command {
    /// The attach that shows `session` on `client`.
    pub(crate) fn show_session(client: ClientId, session: SessionId) -> Command {
        Command::AttachClient { client, session }
    }
}
