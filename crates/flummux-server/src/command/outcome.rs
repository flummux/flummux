//! What comes back from a command: [`Outcome`] on success, [`CommandError`]
//! on failure.

use std::path::PathBuf;

use super::{
    ActivityRow, BufferRow, Command, CommandKind, ExitWatch, PaneRow, PaneScope, SessionRow,
    WaitFor, WindowRow, WindowScope,
};
use crate::bindings::TargetError;
use crate::buffers::BufferError;
use crate::format::ExpandError;
use crate::model::{ClientId, PaneId, SessionId, WindowId};
use crate::policy::Denied;
use crate::pty::SpawnError;
use crate::session_options::OptionError;
use crate::start_dir;
use flummux_protocol::{HIGHLIGHT_MS_RANGE, MAX_WAIT_PATTERN, WAIT_MS_RANGE, WaitEnd, excerpt};

/// The most bytes of text one read may print: a quarter of
/// [`MAX_MESSAGE_LEN`](flummux_protocol::MAX_MESSAGE_LEN), so a reply always
/// fits in a message.
pub(crate) const MAX_OUTPUT_BYTES: usize = flummux_protocol::MAX_MESSAGE_LEN as usize / 4;

/// What a successful command did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// A session was created.
    SessionCreated {
        /// Its id.
        session: SessionId,
        /// Its name.
        name: String,
        /// Its first window.
        window: WindowId,
        /// That window's pane.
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
    /// Input was queued for the pane; `output_at` is its output cursor then,
    /// where the actor may read the pane.
    InputSent {
        /// The pane's output cursor once the input was queued; `None` when
        /// the actor, an agent, may not read the pane outright.
        output_at: Option<u64>,
    },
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
    /// The panes of a window were rearranged.
    PanesArranged,
    /// A pane was closed.
    PaneKilled,
    /// A pane was moved into a window of its own.
    PaneBroken {
        /// The window it is in now: a new one, or its own if it was the only
        /// pane there and that window moved.
        window: WindowId,
        /// The pane.
        pane: PaneId,
    },
    /// A pane was moved beside another.
    PaneJoined,
    /// A respawn of a pane was accepted. The new process starts at once in a
    /// pane whose process had exited, else once the old one has. The old one
    /// is hung up for it at once, or, when a directory was named, only once
    /// that proved usable: if it is not, the respawn is given up and the old
    /// process runs on.
    PaneRespawned {
        /// The pane.
        pane: PaneId,
    },
    /// A pane's border was set to pulse.
    PaneHighlighted,
    /// A pane's view was moved.
    PaneScrolled,
    /// A message, or the pane numbers, was put on a client's screen.
    MessageShown,
    /// `choose-tree`'s tree was opened on a client's screen.
    TreeShown,
    /// A configuration reload was queued; the result is applied when the
    /// file has been read.
    ReloadQueued,
    /// A session was closed.
    SessionKilled,
    /// A window was closed.
    WindowKilled,
    /// A session was renamed.
    SessionRenamed,
    /// A window was renamed.
    WindowRenamed,
    /// An option of a session was set or unset.
    OptionSet,
    /// The server is stopping.
    ServerKilled,
    /// A client's next key is looked up in another key table.
    KeyTableSwitched,

    /// The sessions, by name.
    SessionsListed {
        /// One row per session.
        rows: Vec<SessionRow>,
    },
    /// The windows a listing asked for.
    WindowsListed {
        /// Which windows were asked for.
        scope: WindowScope,
        /// One row per window, by session name, then by index.
        rows: Vec<WindowRow>,
    },
    /// The panes a listing asked for.
    PanesListed {
        /// Which panes were asked for.
        scope: PaneScope,
        /// One row per pane, by session name, then by window index, then in
        /// layout order.
        rows: Vec<PaneRow>,
    },
    /// What agents did.
    AgentActivityListed {
        /// One row per entry that was asked for, oldest first.
        rows: Vec<ActivityRow>,
        /// How many entries of all agents were dropped to keep the history
        /// within its bounds.
        dropped: u64,
    },
    /// The session exists.
    SessionFound {
        /// Its id.
        session: SessionId,
    },

    /// The text of a pane's lines.
    PaneCaptured {
        /// One string per line, without its line ending.
        lines: Vec<String>,
    },
    /// A wait on a pane's output began; its reply comes once it ends.
    WaitStarted {
        /// The pane it watches.
        pane: PaneId,
        /// What ends it.
        until: WaitFor,
        /// The foreground it watches for an exit, when it ends on one;
        /// `None` also when the pane is dead and only its last read is still
        /// to be fed, as the pane's own exit then ends the wait.
        exit: Option<ExitWatch>,
    },
    /// A wait on a pane's output was over as it began: the pane is dead, so
    /// nothing will print in it.
    WaitEnded {
        /// What ended it.
        ended: WaitEnd,
        /// The plain text of the pane's output the wait asked for.
        text: String,
        /// Whether the start of that output was not kept.
        cut: bool,
    },

    /// A paste buffer was written.
    BufferSet {
        /// The buffer's name; `None` when the text was empty and nothing
        /// changed.
        name: Option<String>,
        /// Whether its text was queued for a client's host clipboard.
        clipboard: bool,
    },
    /// A paste buffer was renamed.
    BufferRenamed {
        /// Its new name.
        name: String,
    },
    /// A paste buffer was deleted.
    BufferDeleted,
    /// The paste buffers.
    BuffersListed {
        /// One row per buffer, newest first.
        rows: Vec<BufferRow>,
    },
    /// A paste buffer command for a pane ran.
    Pasted {
        /// Whether anything was queued for the pane: `false` when there was
        /// no buffer to paste, or nothing was left of its text once its
        /// linefeeds were replaced. Then nothing was queued, no bracket
        /// markers either, and the buffer was kept, even with `-d`.
        typed: bool,
        /// The pane's output cursor when the paste was queued, or at the
        /// call when nothing was typed; `None` when the actor, an agent, may
        /// not read the pane outright.
        output_at: Option<u64>,
    },
    /// The policy let an agent ask a person a question.
    QuestionAllowed,
    /// What an agent is doing was noted.
    StateReported,
    /// A pane went into copy mode, or paged up in it.
    CopyModeEntered,
    /// A copy-mode command ran.
    CopyModeActed {
        /// The paste buffer a copy wrote; `None` when nothing was copied.
        buffer: Option<String>,
        /// Whether the copied text was queued for a client's host
        /// clipboard.
        clipboard: bool,
        /// Whether copy mode ended.
        left: bool,
    },
}

/// A command the policy asks the user about, and the kinds it asks for, in
/// the order they are checked.
#[derive(Debug)]
pub struct Ask {
    /// The command, as the actor asked for it, except that a paste names
    /// the buffer it would type and carries that buffer's text in `shown`.
    pub(crate) command: Command,
    /// The kinds whose check asked, in check order, without repeats.
    pub(crate) kinds: Vec<CommandKind>,
}

impl Ask {
    /// The kind the message names: the first that asked.
    fn kind(&self) -> CommandKind {
        self.kinds
            .first()
            .copied()
            .unwrap_or_else(|| self.command.kind())
    }
}

/// Why a command failed. Messages are user-facing.
#[derive(Debug, thiserror::Error)]
pub enum CommandError {
    /// Policy refused the actor.
    #[error("{} denied: {}", .0.kind, .0.reason)]
    Denied(Denied),
    /// Policy lets the actor run the command only once the user confirms it.
    #[error("{} needs the user's confirmation", .0.kind())]
    NeedsConfirmation(Box<Ask>),
    /// A session with this name exists.
    #[error("duplicate session: {0}")]
    DuplicateSession(String),
    /// The requested name cannot be used. The message quotes at most its
    /// first 32 characters.
    #[error("invalid session name: {:?}", excerpt(.0))]
    InvalidSessionName(String),
    /// The requested window name breaks the rules names follow. The message
    /// quotes at most its first 32 characters.
    #[error("invalid window name: {:?}", excerpt(.0))]
    InvalidWindowName(String),
    /// There is nothing to attach to.
    #[error("no sessions")]
    NoSessions,
    /// No session has this name.
    #[error("can't find session: {0}")]
    SessionNotFound(String),
    /// No client has this id.
    #[error("can't find client: {0}")]
    ClientNotFound(ClientId),
    /// The configuration declares no key table with this name.
    #[error("can't find key table: {0}")]
    KeyTableNotFound(String),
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
    /// No agent waits for the person.
    #[error("no agent is waiting")]
    NoAgentWaiting,
    /// No agent runs in any pane.
    #[error("no agent is running in a pane")]
    NoAgentRunning,
    /// Every window index of the session is taken.
    #[error("no free window index")]
    NoFreeWindowIndex,
    /// A new window was asked for at an index a window of the session has.
    #[error("create window failed: index {0} in use")]
    WindowIndexInUse(u32),
    /// The pane has too few cells to split.
    #[error("pane {0} is too small to split")]
    PaneTooSmall(PaneId),
    /// `swap-pane` of panes of two windows, named as `swap-pane -s` and `-t`
    /// were.
    #[error("{0} and {1} are not in the same window")]
    SeparateWindows(PaneId, PaneId),
    /// `break-pane` without `-s` on a window's only pane.
    #[error("can't break with only one pane")]
    OnlyPane,
    /// `join-pane` naming one pane as both source and target.
    #[error("source and target panes must be different")]
    SamePane,
    /// The pane's input backlog has no room for the write.
    #[error("pane {0} is busy")]
    PaneBusy(PaneId),
    /// The pane's process has exited and the pane was kept: nothing reads
    /// what is typed into it.
    #[error("pane {0} is dead")]
    PaneDead(PaneId),
    /// Nothing takes what is typed into the pane: reading or writing its
    /// terminal failed, which closed it, though its process may still run.
    #[error("the terminal of pane {0} is closed")]
    TerminalClosed(PaneId),
    /// A respawn without `kill` of a pane whose process runs.
    #[error("pane {0} is still running")]
    PaneStillRunning(PaneId),
    /// The pane's process has not started yet, or a respawn of it is under
    /// way.
    #[error("pane {0} has not started yet")]
    PaneStarting(PaneId),
    /// The `-c` directory of a command that starts a program expanded to a
    /// path that is not absolute.
    #[error("cannot use the directory {}: not an absolute path", start_dir::quoted(.0))]
    RelativeDirectory(PathBuf),
    /// `source-file` named no file and the server has none of its own.
    #[error("no config file to reload")]
    NoConfigFile,
    /// `source-file` named a path that is not absolute.
    #[error("source-file needs an absolute path: {}", .0.display())]
    RelativeConfigPath(PathBuf),
    /// A binding asks the person for an argument, where nobody can be asked.
    #[error("needs an argument that only a key can ask for")]
    NeedsArgument,
    /// An agent named no pane and was not started inside one.
    #[error("no target pane: this agent was not started inside a pane")]
    NoOriginPane,
    /// An agent that was not started inside a pane reported its state.
    #[error("no pane to report a state for: this agent was not started inside a pane")]
    NoAgentPane,
    /// The pane's process could not start.
    #[error(transparent)]
    Spawn(#[from] SpawnError),
    /// A `-t` target's text names nothing.
    #[error(transparent)]
    Target(#[from] TargetError),
    /// A paste buffer could not be found, named or written.
    #[error(transparent)]
    Buffer(#[from] BufferError),
    /// An option of a session could not be set or unset.
    #[error(transparent)]
    Option(#[from] OptionError),
    /// The command needs an attached client and there is none.
    #[error("no client attached")]
    NoClient,

    /// A listing would have more than `limit` rows.
    #[error(
        "listing too long: more than {limit} rows{}",
        .narrow.map(|narrow| format!("; {narrow}")).unwrap_or_default()
    )]
    ListingTooLong {
        /// The most rows a listing may have.
        limit: usize,
        /// How to narrow the listing, if it can be narrowed.
        narrow: Option<&'static str>,
    },
    /// A listing's text would be longer than `limit` bytes.
    #[error("listing too large: more than {limit} bytes of text; {narrow}")]
    ListingTooLarge {
        /// The most bytes the text may take.
        limit: usize,
        /// How to narrow the listing.
        narrow: &'static str,
    },
    /// A listing's rows would take more than `limit` steps of format
    /// expansion together.
    #[error("listing too costly: its rows take more than {limit} steps to expand; {narrow}")]
    ListingTooCostly {
        /// The most steps the rows may take together.
        limit: usize,
        /// How to narrow the listing.
        narrow: &'static str,
    },

    /// A capture would read more than `limit` cells, lines times columns.
    #[error(
        "capture too large: {lines} lines of {cols} columns, more than {limit} cells; {narrow}"
    )]
    CaptureTooLarge {
        /// The lines asked for.
        lines: usize,
        /// The pane's columns.
        cols: u16,
        /// The most cells a capture may read.
        limit: usize,
        /// How to choose fewer lines.
        narrow: &'static str,
    },
    /// A capture's text would be longer than `limit` bytes.
    #[error("capture too large: more than {limit} bytes of text; {narrow}")]
    CaptureTextTooLarge {
        /// The most bytes the text may take.
        limit: usize,
        /// How to choose fewer lines.
        narrow: &'static str,
    },

    /// A highlight's duration is outside
    /// [`HIGHLIGHT_MS_RANGE`](flummux_protocol::HIGHLIGHT_MS_RANGE).
    #[error("highlight time must be {} to {} ms, not {ms}", HIGHLIGHT_MS_RANGE.start(), HIGHLIGHT_MS_RANGE.end())]
    HighlightTimeOutOfRange {
        /// The milliseconds asked for.
        ms: u32,
    },

    /// A wait's timeout or quiet time is outside
    /// [`WAIT_MS_RANGE`](flummux_protocol::WAIT_MS_RANGE).
    #[error("{what} must be {} to {} ms, not {ms}", WAIT_MS_RANGE.start(), WAIT_MS_RANGE.end())]
    WaitTimeOutOfRange {
        /// Which time: `timeout` or `quiet`.
        what: &'static str,
        /// The milliseconds asked for.
        ms: u32,
    },
    /// A wait's pattern is over
    /// [`MAX_WAIT_PATTERN`](flummux_protocol::MAX_WAIT_PATTERN) bytes.
    #[error("pattern too long: {bytes} bytes, at most {MAX_WAIT_PATTERN}")]
    WaitPatternTooLong {
        /// The pattern's length.
        bytes: usize,
    },
    /// A wait's pattern is not a regular expression, or compiles too large.
    /// The message is the compiler's, which quotes none of the pattern.
    #[error("invalid pattern: {0}")]
    InvalidWaitPattern(String),
    /// A wait that ends on an exit could not read which process group is in
    /// the pane's foreground: its process has not started, or the read
    /// failed.
    #[error("can't tell what runs in {0}'s foreground")]
    ForegroundUnknown(PaneId),
    /// A wait's `after` is ahead of its pane's output cursor: it was never
    /// one of the pane's cursors, which only grow.
    #[error("after {after} is ahead of {pane}'s output, which is at {at}")]
    CursorAhead {
        /// The pane waited on.
        pane: PaneId,
        /// The cursor the wait asked to read from.
        after: u64,
        /// The pane's output cursor at the call.
        at: u64,
    },
    /// A format could not be expanded.
    #[error(transparent)]
    Format(#[from] ExpandError),
    /// A copy-mode command was run on a pane that is not in copy mode.
    #[error("pane {0} is not in copy mode")]
    NotInCopyMode(PaneId),
    /// A copy-mode search found no match of its text.
    #[error("no match for {0:?}")]
    SearchNotFound(String),
    /// A copy-mode search spent its budget before a match.
    #[error("search for {0:?} stopped part way: search again to go on")]
    SearchStopped(String),
    /// `search-again` or `search-reverse` on a pane with no search, or
    /// with none the actor may repeat.
    #[error("no search to repeat")]
    NoSearch,
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(
            CommandError::SamePane.to_string(),
            "source and target panes must be different"
        );
        assert_eq!(CommandError::NoLastWindow.to_string(), "no last window");
        assert_eq!(CommandError::NoLastPane.to_string(), "no last pane");
        assert_eq!(
            CommandError::NoAgentWaiting.to_string(),
            "no agent is waiting"
        );
        assert_eq!(
            CommandError::NoAgentRunning.to_string(),
            "no agent is running in a pane"
        );
    }
}
