//! Typed requests an agent sends through its bridge, and the replies it gets.
//!
//! Postcard encodes enum variants by index, so the order of variants is part
//! of the wire format: variants are only ever appended.

use crate::Size;
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;
use std::path::PathBuf;

/// One request from an agent, carried by
/// [`ClientMessage::AgentRequest`](crate::ClientMessage::AgentRequest).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentRequest {
    /// Splits a pane in two, starting a command in the new pane.
    SplitPane {
        /// The pane to split; `None` means the agent's origin pane (the pane
        /// named in its [`ClientMessage::AgentHello`](crate::ClientMessage::AgentHello)).
        pane: Option<u32>,
        /// How the two panes are arranged.
        axis: SplitAxis,
        /// Program and arguments; the default command when `None`.
        command: Option<Vec<String>>,
        /// Working directory; the session's when `None`.
        cwd: Option<PathBuf>,
        /// Whether the new pane becomes the window's active pane.
        focus: bool,
    },
    /// Starts a new session, detached, at the server's `default-size`, 80 by
    /// 24 unless configured (tmux `new-session -d`). The server refuses a
    /// `name` that breaks the session-name rules.
    NewSession {
        /// The session's name: not empty, at most 64 bytes, and free of
        /// control, bidirectional and zero-width characters. The server
        /// picks one when `None`.
        name: Option<String>,
        /// Program and arguments, run without a shell; the default command
        /// when `None`.
        command: Option<Vec<String>>,
        /// Working directory, an absolute path; the home directory when
        /// `None`.
        cwd: Option<PathBuf>,
    },
    /// Opens a window in a session.
    NewWindow {
        /// The session to open it in; `None` means the session that holds the
        /// agent's origin pane.
        session: Option<u32>,
        /// Program and arguments, run without a shell; the default command
        /// when `None`.
        command: Option<Vec<String>>,
        /// Working directory, an absolute path; the session's when `None`.
        cwd: Option<PathBuf>,
        /// Whether the new window becomes the session's active window.
        focus: bool,
    },
    /// Selects a pane, or moves the selection from one.
    SelectPane {
        /// The pane to select, or to move from when `step` is given; `None`
        /// means the agent's origin pane.
        pane: Option<u32>,
        /// With `None`, selects `pane` in its window. With a step, moves from
        /// `pane` by it.
        step: Option<PaneStep>,
    },
    /// Makes a window its session's active window. There is no relative
    /// step: a listing carries each window's index and active flag.
    SelectWindow {
        /// The window; `None` means the window that holds the agent's origin
        /// pane.
        window: Option<u32>,
    },
    /// Moves a pane's border.
    ResizePane {
        /// The pane; `None` means the agent's origin pane.
        pane: Option<u32>,
        /// The way the border moves.
        direction: PaneDirection,
        /// How far, in cells. Any value is taken and kept within the layout.
        cells: u16,
    },
    /// Toggles the zoom of a window's active pane, as `resize-pane -Z` does.
    ZoomPane {
        /// The window; `None` means the window that holds the agent's origin
        /// pane.
        window: Option<u32>,
    },
    /// Scrolls a pane's view.
    ScrollPane {
        /// The pane; `None` means the agent's origin pane.
        pane: Option<u32>,
        /// Lines back into history, or towards live output when negative.
        /// Any value is taken and kept within the history.
        lines: i32,
    },
    /// Moves a pane into a window of its own.
    BreakPane {
        /// The pane; `None` means the agent's origin pane.
        pane: Option<u32>,
        /// Whether the pane's window becomes the session's active window.
        focus: bool,
    },
    /// Closes a pane.
    KillPane {
        /// The pane; `None` means the agent's origin pane.
        pane: Option<u32>,
    },
    /// Shows a message on every client attached to a session. An agent
    /// cannot name one client: client ids are not on the wire.
    DisplayMessage {
        /// The session; `None` means the session that holds the agent's
        /// origin pane.
        session: Option<u32>,
        /// The message. The server bounds its length.
        text: String,
        /// What it is shown as; the server's configured type when `None`.
        kind: Option<MessageKind>,
        /// Where its box goes; the server's configured position when `None`.
        /// A line ignores it.
        position: Option<MessagePosition>,
        /// How many milliseconds it stays, at most [`MAX_MESSAGE_MS`], 0 to
        /// keep it until a key; the server's configured time when `None`.
        display_time_ms: Option<u32>,
    },
    /// Detaches every client attached to a session (tmux `detach-client -s`).
    DetachClient {
        /// The session; `None` means the session that holds the agent's
        /// origin pane.
        session: Option<u32>,
    },
    /// Closes a session.
    KillSession {
        /// The session; `None` means the session that holds the agent's
        /// origin pane.
        session: Option<u32>,
    },
    /// Closes a window.
    KillWindow {
        /// The window; `None` means the window that holds the agent's origin
        /// pane.
        window: Option<u32>,
    },
    /// Renames a session.
    RenameSession {
        /// The session; `None` means the session that holds the agent's
        /// origin pane.
        session: Option<u32>,
        /// The new name, under the same rules as [`AgentRequest::NewSession`]'s.
        name: String,
    },
    /// Renames a window.
    RenameWindow {
        /// The window; `None` means the window that holds the agent's origin
        /// pane.
        window: Option<u32>,
        /// The new name, under the same rules as [`AgentRequest::NewSession`]'s.
        name: String,
    },
    /// Stops the server.
    KillServer,
    /// Reloads the configuration from a file, as `source-file` does.
    SourceFile {
        /// An absolute path; `None` means the server's own config file: the
        /// one `-f` named, else the first default location that has one.
        path: Option<PathBuf>,
    },
    /// Types into a pane. Answered [`AgentReply::Typed`], with the pane's
    /// output cursor once the keys are queued where the agent may also read
    /// the pane.
    SendKeys {
        /// The pane; `None` means the agent's origin pane.
        pane: Option<u32>,
        /// The items, in order. The server bounds their number and total
        /// length.
        keys: Vec<KeyInput>,
    },
    /// Reads the lines of a pane.
    CapturePane {
        /// The pane; `None` means the agent's origin pane.
        pane: Option<u32>,
        /// The first line, as tmux's `-S`: 0 is the screen's first row and a
        /// negative number reaches into history. `None` is `-`, the oldest
        /// history line. Any value is taken and kept within the history and
        /// screen. A capture past the server's bound fails and is never cut.
        start: Option<i32>,
        /// The last line, as tmux's `-E`, numbered like `start`. `None` is
        /// `-`, the screen's last row.
        end: Option<i32>,
        /// Whether colours and attributes are written as SGR sequences
        /// (tmux `-e`).
        styles: bool,
    },
    /// Lists every session. The server answers at most 4096 rows.
    ListSessions,
    /// Lists windows. The server answers at most 4096 rows.
    ListWindows {
        /// Which windows.
        scope: WindowsOf,
    },
    /// Lists panes. The server answers at most 4096 rows.
    ListPanes {
        /// Which panes.
        scope: PanesOf,
    },
    /// Waits until a pane prints what the agent waits for, then answers
    /// [`AgentReply::Waited`] with what it printed since the call, or from
    /// `after`. Ends at the first condition met; with no condition it ends at
    /// its timeout. Not answered in turn: the agent may send other requests,
    /// [`Cancel`] among them, meanwhile. A wait on a pane whose program has
    /// already exited is answered [`WaitEnd::Exited`] at once, or once the
    /// program's last output is shown.
    ///
    /// [`Cancel`]: AgentRequest::Cancel
    WaitPane {
        /// The pane; `None` means the agent's origin pane.
        pane: Option<u32>,
        /// Ends the wait once what the pane printed since the call, or from
        /// `after`, matches this regular expression (`regex-lite` syntax). The
        /// server refuses a pattern over [`MAX_WAIT_PATTERN`] (1,024) bytes or
        /// one that does not compile.
        pattern: Option<String>,
        /// Ends the wait once the pane has printed nothing for this many
        /// milliseconds, within [`WAIT_MS_RANGE`] (1 to 600,000). The server
        /// refuses any other value.
        quiet_ms: Option<u32>,
        /// Ends the wait when the command in the pane's foreground at the call
        /// exits. When the pane's own process holds the foreground at the
        /// call, the wait ends when the next command run there exits.
        until_exit: bool,
        /// Ends the wait after this many milliseconds whatever happened,
        /// within [`WAIT_MS_RANGE`] (1 to 600,000). The server refuses any
        /// other value.
        timeout_ms: u32,
        /// An output cursor of the pane: an `output_at` that an
        /// [`AgentReply::Typed`] or [`AgentReply::Pasted`] gave. The wait
        /// reads what the pane printed from it on, including what it printed
        /// before the call, from the latest 65,536 bytes the server kept.
        /// `None` reads from the call. A cursor ahead of the pane's output is
        /// refused.
        after: Option<u64>,
    },
    /// Settles the waiting reply of request `id` on this connection early:
    /// that request is answered `Err("request cancelled")` at once, and what
    /// it started carries on (a new pane still starts). This request is then
    /// answered `Done`. A cancel of an id with no waiting reply (unknown,
    /// already answered, or this request's own) changes nothing and is
    /// answered `Done`. A `Cancel` whose own id is that of a request still
    /// waiting is refused as a reused id, like any other request.
    Cancel {
        /// The id of the request to cancel.
        id: u64,
    },
    /// Writes a paste buffer, as `set-buffer` does, answered
    /// [`AgentReply::BufferSet`].
    SetBuffer {
        /// The buffer; `None` adds a new automatic buffer (`bufferN`), or
        /// with `append` appends to the newest one.
        name: Option<String>,
        /// The text: UTF-8, at most 1,048,576 bytes once written. Empty text
        /// changes nothing.
        text: String,
        /// Whether to append to the buffer instead of replacing its text.
        append: bool,
        /// Whether to send the buffer's text to the host clipboard of the
        /// attached client used most recently, or, when a person is asked
        /// to confirm it, of the client that confirms it (`set-buffer -w`).
        clipboard: bool,
    },
    /// Renames a paste buffer, as `set-buffer -n` does, replacing any buffer
    /// already called `new_name`. Answered [`AgentReply::BufferSet`] naming
    /// the buffer by its new name.
    RenameBuffer {
        /// The buffer; `None` is the newest automatic one.
        name: Option<String>,
        /// Its new name.
        new_name: String,
    },
    /// Types a paste buffer into a pane, as `paste-buffer` does. Answered
    /// [`AgentReply::Pasted`].
    PasteBuffer {
        /// The pane; `None` means the agent's origin pane.
        pane: Option<u32>,
        /// The buffer; `None` is the newest automatic one.
        name: Option<String>,
        /// Whether to delete the buffer once its text is queued for the pane.
        delete: bool,
        /// Whether to wrap the text in bracketed paste markers when the
        /// pane's program asked for them.
        bracket: bool,
        /// What each linefeed is typed as; `None` is a carriage return.
        separator: Option<String>,
    },
    /// Deletes a paste buffer, as `delete-buffer` does. Answered
    /// [`AgentReply::Done`].
    DeleteBuffer {
        /// The buffer; `None` is the newest automatic one.
        name: Option<String>,
    },
    /// Lists every paste buffer, newest first, answered
    /// [`AgentReply::Buffers`].
    ListBuffers,
    /// Moves a pane beside another, in its own window or another, splitting
    /// that one (tmux `join-pane`).
    JoinPane {
        /// The pane to move; `None` means the agent's origin pane.
        pane: Option<u32>,
        /// The pane it goes beside.
        beside: u32,
        /// Where it goes: right of `beside`, or below it.
        axis: SplitAxis,
        /// Whether it becomes its window's active pane and that window its
        /// session's active window.
        focus: bool,
    },
    /// Arranges the panes of a window as a preset layout, unzooming it
    /// (tmux `select-layout`, `next-layout`, `previous-layout`). A window of
    /// one pane is left as it is.
    SelectLayout {
        /// The window; `None` means the window that holds the agent's origin
        /// pane.
        window: Option<u32>,
        /// Which layout.
        layout: LayoutStep,
    },
    /// Exchanges the places of two panes of one window, unzooming it (tmux
    /// `swap-pane`). Panes of different windows are refused.
    SwapPane {
        /// The pane that takes the other's place, and becomes the window's
        /// active pane when `focus` (tmux's `-t`); `None` means the agent's
        /// origin pane.
        pane: Option<u32>,
        /// The pane that changes places with it (tmux's `-s`, `-D` or `-U`).
        with: SwapWith,
        /// Whether `pane` becomes the window's active pane. Without it the
        /// active pane is the same pane as before.
        focus: bool,
    },
    /// Moves every pane of a window one place along its layout order,
    /// unzooming it (tmux `rotate-window`). The pane that arrives in the
    /// active pane's place becomes the active pane.
    RotateWindow {
        /// The window; `None` means the window that holds the agent's origin
        /// pane.
        window: Option<u32>,
        /// Whether each pane moves one place on, the last to the first place
        /// (tmux `-D`), rather than one place back, the first to the last
        /// (tmux `-U`).
        down: bool,
    },
    /// Starts a new process in a pane, as tmux's `respawn-pane` does, on a
    /// fresh screen at the pane's size. Answered `Done` once the process has
    /// started, or with why it could not start. A pane whose process still
    /// runs is refused unless `kill` is set.
    RespawnPane {
        /// The pane; `None` means the agent's origin pane.
        pane: Option<u32>,
        /// Whether a process still running in the pane is hung up first; the
        /// new one starts once it has exited.
        kill: bool,
        /// Program and arguments, run without a shell; the pane's last command
        /// when `None`.
        command: Option<Vec<String>>,
        /// Working directory, an absolute path; the pane's last one when
        /// `None`.
        cwd: Option<PathBuf>,
    },
    /// Pulses a pane's border and ripples its cells to draw the person's eye
    /// to it. Answered `Done` once the pulse has started.
    HighlightPane {
        /// The pane; `None` means the agent's origin pane.
        pane: Option<u32>,
        /// How long the pulse runs in milliseconds, within
        /// [`HIGHLIGHT_MS_RANGE`] (100 to 10,000); `None` means
        /// [`DEFAULT_HIGHLIGHT_MS`]. The server refuses any other value.
        duration_ms: Option<u32>,
    },
    /// Sets or unsets one option of a session, as `set-option` does. Answered
    /// `Done` once it is applied; the server refuses a name it cannot set, a
    /// value or a name beyond its bounds, and a session the agent may not
    /// change.
    SetOption {
        /// The session; `None` means the session that holds the agent's
        /// origin pane.
        session: Option<u32>,
        /// The option as `set-option` spells it: a user option with its `@`, or
        /// `destroy-unattached`.
        name: String,
        /// The new value; `None` unsets the option.
        value: Option<String>,
    },
    /// Asks a person a question in a box on the attached client used most
    /// recently. Answered [`AgentReply::Prompted`] once the question ends, or
    /// with [`PromptEnd::Pending`] once `wait_ms` runs out; a
    /// question that waits its turn holds back no other request. While that
    /// client shows the agent's origin pane, no box shows and it is answered
    /// with [`PromptEnd::PaneVisible`] instead. The server refuses a question
    /// that breaks a bound said to be refused below.
    PromptUser {
        /// The agent's name for the question, for
        /// [`AgentRequest::AwaitPrompt`] and
        /// [`AgentRequest::WithdrawPrompt`]: 1 to [`MAX_PROMPT_ID`] bytes
        /// with no hidden character, and of none of the agent's questions
        /// that have not ended or whose result is kept. Any other is refused.
        id: String,
        /// A line over the text.
        title: Option<String>,
        /// What is asked. An empty one is refused.
        text: String,
        /// What to choose from. More than [`MAX_PROMPT_OPTIONS`] are refused.
        options: Vec<PromptOption>,
        /// Whether several options may be chosen; refused without options.
        multiple: bool,
        /// Whether the person may type an answer. Without options they always
        /// may.
        allow_text: bool,
        /// Ends the question this many milliseconds after it first shows,
        /// within [`PROMPT_MS_RANGE`]. The server refuses any other value.
        /// `None` leaves it until it is answered.
        timeout_ms: Option<u64>,
        /// Answers this request [`PromptEnd::Pending`] this many milliseconds
        /// after it arrives if the question has not ended by then, within
        /// [`PROMPT_MS_RANGE`]. The server refuses any other value. The
        /// question stays, for [`AgentRequest::AwaitPrompt`] to wait for.
        /// `None` waits until the question ends.
        wait_ms: Option<u64>,
    },
    /// Takes back the agent's own question `id`, which then ends
    /// [`PromptEnd::Withdrawn`]. Answered `Done` whether or not there is one;
    /// one that arrives after this never shows.
    WithdrawPrompt {
        /// The `id` its [`AgentRequest::PromptUser`] gave.
        id: String,
    },
    /// Waits for the agent's own question `id`, which an earlier request left
    /// [`PromptEnd::Pending`]. Answered as [`AgentRequest::PromptUser`] is,
    /// also when the question ended in between. Refused for a question the
    /// server does not know, or that another request waits for.
    AwaitPrompt {
        /// The `id` its [`AgentRequest::PromptUser`] gave.
        id: String,
        /// Answers this request [`PromptEnd::Pending`] this many milliseconds
        /// after it arrives if the question has not ended by then, within
        /// [`PROMPT_MS_RANGE`]. The server refuses any other value.
        wait_ms: u64,
    },
    /// Says what the agent is doing, for the pane it was started in. Refused
    /// for an agent started outside any pane and once that pane has closed.
    /// Answered `Done`.
    ReportState {
        /// What it is doing.
        state: ReportedState,
    },
}

/// What an agent says it is doing, in an [`AgentRequest::ReportState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReportedState {
    /// It is busy with a task.
    Working,
    /// It cannot go on without the person.
    Waiting,
    /// It has nothing to do.
    Idle,
}

/// An option of an [`AgentRequest::PromptUser`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptOption {
    /// Its name. An empty one is refused.
    pub label: String,
    /// What is said under it.
    pub description: Option<String>,
}

/// How an [`AgentRequest::PromptUser`] ended, or that it has not yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PromptEnd {
    /// The person answered it.
    Answered {
        /// The options chosen, counted from 0, in ascending order.
        chosen: Vec<u8>,
        /// The text typed, if it is part of the answer.
        text: Option<String>,
    },
    /// The person closed it without an answer.
    Dismissed,
    /// Its time ran out.
    Timeout,
    /// The agent took it back.
    Withdrawn,
    /// The client it was on detached.
    ClientGone,
    /// No client is attached to ask.
    NoClient,
    /// A part of it is too long, or it does not fit the client's screen.
    CannotShow,
    /// The agent has the most unfinished questions it may have.
    TooMany,
    /// It has not ended: the time its request may wait ran out first.
    Pending,
    /// It was not shown, because the person can see the agent's pane: the
    /// agent is to ask there.
    PaneVisible,
}

/// What [`AgentRequest::DisplayMessage`] shows its message as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MessageKind {
    /// A box over the panes.
    Box,
    /// One row of the client's terminal.
    Line,
}

/// Where the box of an [`AgentRequest::DisplayMessage`] goes on a client's
/// terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MessagePosition {
    /// The top-left corner.
    TopLeft,
    /// The top edge, centred across it.
    Top,
    /// The top-right corner.
    TopRight,
    /// The middle of the whole terminal.
    Center,
    /// The bottom-left corner.
    BottomLeft,
    /// The bottom edge, centred across it.
    Bottom,
    /// The bottom-right corner.
    BottomRight,
}

/// One of tmux's preset layouts, in the order `next-layout` visits them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PresetLayout {
    /// Every pane side by side, full height.
    EvenHorizontal,
    /// Every pane stacked, full width.
    EvenVertical,
    /// The first pane on top, the others side by side below it.
    MainHorizontal,
    /// The others side by side on top, the first pane below them.
    MainHorizontalMirrored,
    /// The first pane on the left, the others stacked to its right.
    MainVertical,
    /// The others stacked on the left, the first pane to their right.
    MainVerticalMirrored,
    /// Rows of equal columns.
    Tiled,
}

/// Which arrangement [`AgentRequest::SelectLayout`] applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LayoutStep {
    /// This preset.
    Preset(PresetLayout),
    /// The preset after the window's last one, wrapping; the first when it
    /// has none.
    Next,
    /// The preset before the window's last one, wrapping; the last when it
    /// has none.
    Previous,
}

/// The pane [`AgentRequest::SwapPane`] exchanges places with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SwapWith {
    /// This pane, which must be in the same window.
    Pane(u32),
    /// The pane after the target in the window's layout order, wrapping.
    Next,
    /// The pane before the target in the window's layout order, wrapping.
    Previous,
}

/// The milliseconds a wait's `timeout_ms` and `quiet_ms` may each be. The
/// server refuses a value outside this range; it never clamps one.
pub const WAIT_MS_RANGE: RangeInclusive<u32> = 1..=600_000;
/// The `timeout_ms` of a wait whose caller names none. The wire carries a
/// timeout with every wait, so the front end fills this in.
pub const DEFAULT_WAIT_TIMEOUT_MS: u32 = 30_000;
/// The milliseconds a highlight's `duration_ms` may be. The server refuses a
/// value outside this range; it never clamps one.
pub const HIGHLIGHT_MS_RANGE: RangeInclusive<u32> = 100..=10_000;
/// How many milliseconds a highlight whose `duration_ms` is `None` runs. The
/// server fills this in.
pub const DEFAULT_HIGHLIGHT_MS: u32 = 3_000;
/// The most milliseconds an [`AgentRequest::DisplayMessage`]'s
/// `display_time_ms` may be. The server refuses a longer time; it never
/// clamps one.
pub const MAX_MESSAGE_MS: u32 = 60_000;
/// The most bytes of [`AgentReply::Waited`]'s text: the latest are kept.
pub const MAX_WAIT_TEXT: usize = 65_536;
/// The longest pattern, in bytes, an [`AgentRequest::WaitPane`] may carry.
pub const MAX_WAIT_PATTERN: usize = 1_024;
/// The milliseconds the `timeout_ms` and `wait_ms` of an
/// [`AgentRequest::PromptUser`] and the `wait_ms` of an
/// [`AgentRequest::AwaitPrompt`] may be, a second to a day. The server refuses
/// a value outside this range; it never clamps one.
pub const PROMPT_MS_RANGE: RangeInclusive<u64> = 1_000..=86_400_000;
/// The most options an [`AgentRequest::PromptUser`] may have.
pub const MAX_PROMPT_OPTIONS: usize = 9;
/// The most bytes of an [`AgentRequest::PromptUser`]'s `id`.
pub const MAX_PROMPT_ID: usize = 64;

/// What ended an [`AgentRequest::WaitPane`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WaitEnd {
    /// The pattern matched.
    Pattern,
    /// The pane was quiet for the quiet time.
    Quiet,
    /// The foreground command exited, or the pane's program did while the
    /// pane stayed.
    Exited,
    /// The timeout came first.
    Timeout,
    /// The pane closed.
    PaneClosed,
}

/// A direction in a window's layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaneDirection {
    /// Towards the top.
    Up,
    /// Towards the bottom.
    Down,
    /// Towards the left.
    Left,
    /// Towards the right.
    Right,
}

/// A move of the selection from a pane, for [`AgentRequest::SelectPane`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaneStep {
    /// To the neighbour in a direction.
    Towards(PaneDirection),
    /// To the next pane in layout order.
    Next,
    /// To the previous pane in layout order.
    Previous,
    /// To the pane that was active before.
    Last,
}

/// One item typed by [`AgentRequest::SendKeys`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyInput {
    /// Text, typed as it is.
    Text(String),
    /// A key name as `send-keys` spells it (`Enter`, `C-c`). The server
    /// parses it and encodes it for the pane's modes.
    Key(String),
}

/// Which windows [`AgentRequest::ListWindows`] lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WindowsOf {
    /// The windows of a session; `None` means the session that holds the
    /// agent's origin pane.
    Session(Option<u32>),
    /// Every session's windows (tmux `-a`).
    All,
}

/// Which panes [`AgentRequest::ListPanes`] lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PanesOf {
    /// The panes of a window; `None` means the window that holds the agent's
    /// origin pane.
    Window(Option<u32>),
    /// The panes of a session; `None` means the session that holds the
    /// agent's origin pane.
    Session(Option<u32>),
    /// Every session's panes (tmux `-a`).
    All,
}

/// How the two panes of a split are arranged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SplitAxis {
    /// Side by side (tmux `split-window -h`).
    LeftRight,
    /// One above the other (tmux `split-window -v`).
    TopBottom,
}

/// What a successful [`AgentRequest`] produced, carried by
/// [`ServerMessage::AgentReply`](crate::ServerMessage::AgentReply).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentReply {
    /// An [`AgentRequest::SplitPane`] created a pane.
    PaneCreated {
        /// The new pane's id.
        pane: u32,
    },
    /// The request succeeded and has nothing to return.
    Done,
    /// An [`AgentRequest::NewSession`] created a session.
    SessionCreated {
        /// The new session's id.
        session: u32,
        /// Its first window's id.
        window: u32,
        /// That window's pane's id.
        pane: u32,
    },
    /// An [`AgentRequest::NewWindow`] or [`AgentRequest::BreakPane`] put a
    /// pane in a window of its own: a new one, or the one that a `BreakPane`
    /// of its only pane moved.
    WindowCreated {
        /// That window's id.
        window: u32,
        /// Its pane's id.
        pane: u32,
    },
    /// An [`AgentRequest::CapturePane`] read lines.
    Captured {
        /// The lines read, each followed by `\n`, as `capture-pane -p` prints
        /// them. At most 4 MiB.
        text: String,
    },
    /// An [`AgentRequest::ListSessions`] answer, at most 4096 rows.
    Sessions {
        /// The rows.
        sessions: Vec<SessionInfo>,
    },
    /// An [`AgentRequest::ListWindows`] answer, at most 4096 rows.
    Windows {
        /// The rows.
        windows: Vec<WindowInfo>,
    },
    /// An [`AgentRequest::ListPanes`] answer, at most 4096 rows.
    Panes {
        /// The rows.
        panes: Vec<PaneInfo>,
    },
    /// An [`AgentRequest::WaitPane`] ended. A timeout is an answer, not an
    /// error.
    Waited {
        /// Which condition ended it.
        ended: WaitEnd,
        /// What the pane printed since the call, or from the wait's `after`,
        /// as plain text: no escape sequences, and no control characters but
        /// newline and tab. At most [`MAX_WAIT_TEXT`] (65,536) bytes, the
        /// latest kept, cut at a character boundary.
        text: String,
        /// Set when the start of that output is missing from `text`: it was
        /// left out to keep within the bound, was not kept for the wait's
        /// `after`, or was dropped before the server showed it.
        cut: bool,
    },
    /// An [`AgentRequest::SetBuffer`] or [`AgentRequest::RenameBuffer`]
    /// answer.
    BufferSet {
        /// The buffer written or renamed, by its name now; `None` when the
        /// text was empty and nothing changed.
        name: Option<String>,
        /// Whether its text was queued for a client's host clipboard.
        clipboard: bool,
    },
    /// An [`AgentRequest::ListBuffers`] answer, newest first.
    Buffers {
        /// The rows.
        buffers: Vec<BufferInfo>,
    },
    /// An [`AgentRequest::PasteBuffer`] answer.
    Pasted {
        /// Whether anything was typed into the pane: `false` when there was
        /// no buffer to paste, or nothing was left of its text once its
        /// linefeeds were replaced by the separator. Then nothing was sent,
        /// no bracket markers either, and the buffer was kept, even with
        /// `delete`.
        typed: bool,
        /// The pane's output cursor when the paste was queued, or at the call
        /// when nothing was typed; `None` when the agent may not read the
        /// pane outright (`pane.read` denied, or asking the user first).
        output_at: Option<u64>,
    },
    /// An [`AgentRequest::SendKeys`] queued its keys. `output_at` is the
    /// pane's output cursor then (the count of the bytes the pane had
    /// printed since it was created), where the agent may read the pane.
    Typed {
        /// The pane's output cursor once the keys were queued; `None` when
        /// the agent may not read the pane outright (`pane.read` denied, or
        /// asking the user first).
        output_at: Option<u64>,
    },
    /// An [`AgentRequest::PromptUser`] or [`AgentRequest::AwaitPrompt`] is
    /// done waiting.
    Prompted {
        /// How the question ended, if it did.
        end: PromptEnd,
    },
}

/// One paste buffer in [`AgentReply::Buffers`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BufferInfo {
    /// The buffer's name.
    pub name: String,
    /// How many bytes of text it holds.
    pub bytes: u32,
    /// Whether the server named it (`bufferN`), so that `buffer-limit`
    /// counts it.
    pub automatic: bool,
    /// The id of the agent that holds it as its writer
    /// (`AgentWelcome.agent`); `None` when none does: a person or a pane's
    /// program wrote it, or someone other than its writer appended to it,
    /// or a person renamed it.
    pub agent: Option<u64>,
    /// Its first 50 characters. The server sends each control, bidi
    /// formatting or zero-width character in them as U+FFFD.
    pub sample: String,
}

/// One session in [`AgentReply::Sessions`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    /// The session's id.
    pub id: u32,
    /// Its name.
    pub name: String,
    /// How many windows it has.
    pub windows: u32,
    /// How many clients are attached to it.
    pub attached: u32,
}

/// One window in [`AgentReply::Windows`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowInfo {
    /// The window's id.
    pub id: u32,
    /// The id of the session that holds it.
    pub session: u32,
    /// Its index in that session.
    pub index: u32,
    /// Its name.
    pub name: String,
    /// Whether it is its session's active window.
    pub active: bool,
    /// Whether one of its panes is zoomed.
    pub zoomed: bool,
    /// How many panes it has.
    pub panes: u32,
    /// The size of its layout.
    pub size: Size,
}

/// One pane in [`AgentReply::Panes`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneInfo {
    /// The pane's id.
    pub id: u32,
    /// The id of the window that holds it.
    pub window: u32,
    /// The id of the session that holds that window.
    pub session: u32,
    /// Whether it is its window's active pane.
    pub active: bool,
    /// The size its program last accepted.
    pub size: Size,
    /// The title the pane's program last set with OSC 0 or 2, at most 1,024
    /// bytes as set; empty until it sets one. The server sends each control,
    /// bidi formatting or zero-width character in it as U+FFFD.
    pub title: String,
    /// The name of the foreground process or, when that cannot be read, of the
    /// process the pane started, when known. The server sends each control,
    /// bidi formatting or zero-width character in it as U+FFFD.
    pub command: Option<String>,
    /// The id of the process the pane started, once it has started (tmux
    /// `pane_pid`).
    pub pid: Option<u32>,
    /// The lines of history a capture's `start` can reach back.
    pub history: u32,
    /// The id of the agent that created it (`AgentWelcome.agent`); `None` for
    /// a person's pane.
    pub agent: Option<u64>,
    /// That agent's label while it is connected; `None` once it has gone, or
    /// for a person's pane.
    pub agent_label: Option<String>,
    /// Whether its process has exited and `remain-on-exit` kept it (tmux
    /// `pane_dead`).
    pub dead: bool,
    /// The status its process exited with, when it is dead and exited
    /// (tmux `pane_dead_status`).
    pub dead_status: Option<i32>,
    /// The signal that killed its process, when it is dead and was killed
    /// (tmux `pane_dead_signal`).
    pub dead_signal: Option<i32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes<T: Serialize>(value: &T) -> Vec<u8> {
        postcard::to_stdvec(value).unwrap()
    }

    fn argv(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    type Table<T> = Vec<(T, &'static [u8])>;

    fn assert_encodings<T: Serialize + std::fmt::Debug>(
        table: impl IntoIterator<Item = (T, &'static [u8])>,
    ) {
        for (value, expected) in table {
            assert_eq!(bytes(&value), expected, "{value:?}");
        }
    }

    fn session_requests() -> Table<AgentRequest> {
        vec![
            (
                AgentRequest::NewSession {
                    name: Some("w".into()),
                    command: Some(argv(&["sh"])),
                    cwd: Some("/tmp".into()),
                },
                b"\x01\x01\x01w\x01\x01\x02sh\x01\x04/tmp",
            ),
            (
                AgentRequest::NewSession {
                    name: None,
                    command: None,
                    cwd: None,
                },
                b"\x01\x00\x00\x00",
            ),
            (
                AgentRequest::NewWindow {
                    session: Some(2),
                    command: None,
                    cwd: None,
                    focus: true,
                },
                b"\x02\x01\x02\x00\x00\x01",
            ),
        ]
    }

    fn selection_requests() -> Table<AgentRequest> {
        vec![
            (
                AgentRequest::SelectPane {
                    pane: Some(3),
                    step: Some(PaneStep::Towards(PaneDirection::Left)),
                },
                b"\x03\x01\x03\x01\x00\x02",
            ),
            (
                AgentRequest::SelectPane {
                    pane: None,
                    step: Some(PaneStep::Next),
                },
                b"\x03\x00\x01\x01",
            ),
            (
                AgentRequest::SelectPane {
                    pane: None,
                    step: Some(PaneStep::Previous),
                },
                b"\x03\x00\x01\x02",
            ),
            (
                AgentRequest::SelectPane {
                    pane: None,
                    step: Some(PaneStep::Last),
                },
                b"\x03\x00\x01\x03",
            ),
            (
                AgentRequest::SelectPane {
                    pane: None,
                    step: None,
                },
                b"\x03\x00\x00",
            ),
            (
                AgentRequest::SelectWindow { window: Some(1) },
                b"\x04\x01\x01",
            ),
        ]
    }

    fn pane_requests() -> Table<AgentRequest> {
        vec![
            (
                AgentRequest::ResizePane {
                    pane: None,
                    direction: PaneDirection::Down,
                    cells: 300,
                },
                b"\x05\x00\x01\xac\x02",
            ),
            (
                AgentRequest::ResizePane {
                    pane: None,
                    direction: PaneDirection::Up,
                    cells: 1,
                },
                b"\x05\x00\x00\x01",
            ),
            (
                AgentRequest::ResizePane {
                    pane: None,
                    direction: PaneDirection::Right,
                    cells: 1,
                },
                b"\x05\x00\x03\x01",
            ),
            (AgentRequest::ZoomPane { window: None }, b"\x06\x00"),
            (
                AgentRequest::ScrollPane {
                    pane: Some(4),
                    lines: -3,
                },
                b"\x07\x01\x04\x05",
            ),
            (
                AgentRequest::BreakPane {
                    pane: Some(1),
                    focus: false,
                },
                b"\x08\x01\x01\x00",
            ),
            (AgentRequest::KillPane { pane: Some(5) }, b"\x09\x01\x05"),
        ]
    }

    fn message_requests() -> Table<AgentRequest> {
        vec![
            (
                AgentRequest::DisplayMessage {
                    session: None,
                    text: "hi".into(),
                    kind: None,
                    position: None,
                    display_time_ms: None,
                },
                b"\x0a\x00\x02hi\x00\x00\x00",
            ),
            (
                AgentRequest::DisplayMessage {
                    session: Some(1),
                    text: "hi".into(),
                    kind: Some(MessageKind::Line),
                    position: Some(MessagePosition::BottomLeft),
                    display_time_ms: Some(5000),
                },
                b"\x0a\x01\x01\x02hi\x01\x01\x01\x04\x01\x88\x27",
            ),
            (
                AgentRequest::DetachClient { session: Some(0) },
                b"\x0b\x01\x00",
            ),
            (
                AgentRequest::KillSession { session: Some(1) },
                b"\x0c\x01\x01",
            ),
            (AgentRequest::KillWindow { window: None }, b"\x0d\x00"),
            (
                AgentRequest::RenameSession {
                    session: None,
                    name: "a".into(),
                },
                b"\x0e\x00\x01a",
            ),
            (
                AgentRequest::RenameWindow {
                    window: Some(2),
                    name: "b".into(),
                },
                b"\x0f\x01\x02\x01b",
            ),
            (AgentRequest::KillServer, b"\x10"),
            (
                AgentRequest::SourceFile {
                    path: Some("/c".into()),
                },
                b"\x11\x01\x02/c",
            ),
            (AgentRequest::SourceFile { path: None }, b"\x11\x00"),
        ]
    }

    fn read_and_input_requests() -> Table<AgentRequest> {
        vec![
            (
                AgentRequest::SendKeys {
                    pane: Some(1),
                    keys: vec![KeyInput::Text("ls".into()), KeyInput::Key("Enter".into())],
                },
                b"\x12\x01\x01\x02\x00\x02ls\x01\x05Enter",
            ),
            (
                AgentRequest::CapturePane {
                    pane: None,
                    start: Some(-100),
                    end: None,
                    styles: true,
                },
                b"\x13\x00\x01\xc7\x01\x00\x01",
            ),
            (
                AgentRequest::CapturePane {
                    pane: Some(2),
                    start: Some(0),
                    end: Some(5),
                    styles: false,
                },
                b"\x13\x01\x02\x01\x00\x01\x0a\x00",
            ),
            (AgentRequest::ListSessions, b"\x14"),
            (
                AgentRequest::ListWindows {
                    scope: WindowsOf::All,
                },
                b"\x15\x01",
            ),
            (
                AgentRequest::ListWindows {
                    scope: WindowsOf::Session(Some(3)),
                },
                b"\x15\x00\x01\x03",
            ),
            (
                AgentRequest::ListPanes {
                    scope: PanesOf::Window(None),
                },
                b"\x16\x00\x00",
            ),
            (
                AgentRequest::ListPanes {
                    scope: PanesOf::Session(Some(1)),
                },
                b"\x16\x01\x01\x01",
            ),
            (
                AgentRequest::ListPanes {
                    scope: PanesOf::All,
                },
                b"\x16\x02",
            ),
        ]
    }

    fn wait_and_cancel_requests() -> Table<AgentRequest> {
        vec![
            (
                AgentRequest::WaitPane {
                    pane: Some(1),
                    pattern: Some("ok".into()),
                    quiet_ms: Some(500),
                    until_exit: true,
                    timeout_ms: 30_000,
                    after: Some(300),
                },
                b"\x17\x01\x01\x01\x02ok\x01\xf4\x03\x01\xb0\xea\x01\x01\xac\x02",
            ),
            (
                AgentRequest::WaitPane {
                    pane: None,
                    pattern: None,
                    quiet_ms: None,
                    until_exit: false,
                    timeout_ms: 0,
                    after: None,
                },
                b"\x17\x00\x00\x00\x00\x00\x00",
            ),
            (AgentRequest::Cancel { id: 300 }, b"\x18\xac\x02"),
        ]
    }

    fn join_requests() -> Table<AgentRequest> {
        vec![
            (
                AgentRequest::JoinPane {
                    pane: Some(2),
                    beside: 3,
                    axis: SplitAxis::LeftRight,
                    focus: true,
                },
                b"\x1e\x01\x02\x03\x00\x01",
            ),
            (
                AgentRequest::JoinPane {
                    pane: None,
                    beside: 300,
                    axis: SplitAxis::TopBottom,
                    focus: false,
                },
                b"\x1e\x00\xac\x02\x01\x00",
            ),
        ]
    }

    fn arrange_requests() -> Table<AgentRequest> {
        vec![
            (
                AgentRequest::SelectLayout {
                    window: Some(2),
                    layout: LayoutStep::Preset(PresetLayout::Tiled),
                },
                b"\x1f\x01\x02\x00\x06",
            ),
            (
                AgentRequest::SelectLayout {
                    window: None,
                    layout: LayoutStep::Next,
                },
                b"\x1f\x00\x01",
            ),
            (
                AgentRequest::SwapPane {
                    pane: Some(1),
                    with: SwapWith::Pane(3),
                    focus: true,
                },
                b"\x20\x01\x01\x00\x03\x01",
            ),
            (
                AgentRequest::SwapPane {
                    pane: None,
                    with: SwapWith::Previous,
                    focus: false,
                },
                b"\x20\x00\x02\x00",
            ),
            (
                AgentRequest::RotateWindow {
                    window: None,
                    down: true,
                },
                b"\x21\x00\x01",
            ),
        ]
    }

    /// Asserts that each of `values` is encoded as its place among them.
    fn assert_encoded_by_index<T: Serialize + std::fmt::Debug>(values: &[T]) {
        for (index, value) in (0_u8..).zip(values) {
            assert_eq!(bytes(value), [index], "{value:?}");
        }
    }

    #[test]
    fn preset_layouts_are_in_tmuxs_cycle_order() {
        use PresetLayout::*;
        let cycle = [
            EvenHorizontal,
            EvenVertical,
            MainHorizontal,
            MainHorizontalMirrored,
            MainVertical,
            MainVerticalMirrored,
            Tiled,
        ];
        assert_encoded_by_index(&cycle);
    }

    #[test]
    fn how_a_message_is_shown_is_encoded_by_index() {
        use MessagePosition::*;
        assert_encoded_by_index(&[MessageKind::Box, MessageKind::Line]);
        let positions = [
            TopLeft,
            Top,
            TopRight,
            Center,
            BottomLeft,
            Bottom,
            BottomRight,
        ];
        assert_encoded_by_index(&positions);
    }

    fn respawn_requests() -> Table<AgentRequest> {
        vec![
            (
                AgentRequest::RespawnPane {
                    pane: Some(2),
                    kill: true,
                    command: Some(argv(&["make", "test"])),
                    cwd: Some("/srv".into()),
                },
                b"\x22\x01\x02\x01\x01\x02\x04make\x04test\x01\x04/srv",
            ),
            (
                AgentRequest::RespawnPane {
                    pane: None,
                    kill: false,
                    command: None,
                    cwd: None,
                },
                b"\x22\x00\x00\x00\x00",
            ),
        ]
    }

    fn highlight_requests() -> Table<AgentRequest> {
        vec![
            (
                AgentRequest::HighlightPane {
                    pane: Some(2),
                    duration_ms: Some(1000),
                },
                b"\x23\x01\x02\x01\xe8\x07",
            ),
            (
                AgentRequest::HighlightPane {
                    pane: None,
                    duration_ms: None,
                },
                b"\x23\x00\x00",
            ),
        ]
    }

    #[test]
    fn the_set_option_request_encoding_is_frozen() {
        let table: Table<AgentRequest> = vec![
            (
                AgentRequest::SetOption {
                    session: Some(2),
                    name: "@x".into(),
                    value: Some("1".into()),
                },
                b"\x24\x01\x02\x02@x\x01\x011",
            ),
            (
                AgentRequest::SetOption {
                    session: None,
                    name: "@x".into(),
                    value: None,
                },
                b"\x24\x00\x02@x\x00",
            ),
        ];
        assert_encodings(table);
    }

    #[test]
    fn the_report_state_request_encodings_are_frozen() {
        let report = |state| AgentRequest::ReportState { state };
        let table: Table<AgentRequest> = vec![
            (report(ReportedState::Working), b"\x28\x00"),
            (report(ReportedState::Waiting), b"\x28\x01"),
            (report(ReportedState::Idle), b"\x28\x02"),
        ];
        assert_encodings(table);
    }

    #[test]
    fn the_prompt_request_encodings_are_frozen() {
        let option = |label: &str, description: Option<&str>| PromptOption {
            label: label.into(),
            description: description.map(str::to_owned),
        };
        let table: Table<AgentRequest> = vec![
            (
                AgentRequest::PromptUser {
                    id: "q".into(),
                    title: Some("t".into()),
                    text: "x?".into(),
                    options: vec![option("a", Some("d")), option("b", None)],
                    multiple: true,
                    allow_text: false,
                    timeout_ms: Some(1_000),
                    wait_ms: Some(2_000),
                },
                b"\x25\x01q\x01\x01t\x02x?\x02\x01a\x01\x01d\x01b\x00\x01\x00\x01\xe8\x07\x01\xd0\x0f",
            ),
            (
                AgentRequest::PromptUser {
                    id: "q".into(),
                    title: None,
                    text: "x".into(),
                    options: vec![],
                    multiple: false,
                    allow_text: true,
                    timeout_ms: None,
                    wait_ms: None,
                },
                b"\x25\x01q\x00\x01x\x00\x00\x01\x00\x00",
            ),
            (
                AgentRequest::WithdrawPrompt { id: "q".into() },
                b"\x26\x01q",
            ),
            (
                AgentRequest::AwaitPrompt {
                    id: "q".into(),
                    wait_ms: 1_000,
                },
                b"\x27\x01q\xe8\x07",
            ),
        ];
        assert_encodings(table);
    }

    #[test]
    fn the_prompt_reply_encodings_are_frozen() {
        let answered = |chosen: &[u8], text: Option<&str>| PromptEnd::Answered {
            chosen: chosen.to_vec(),
            text: text.map(str::to_owned),
        };
        let table: Table<PromptEnd> = vec![
            (
                answered(&[0, 2], Some("x")),
                b"\x0d\x00\x02\x00\x02\x01\x01x",
            ),
            (answered(&[1], None), b"\x0d\x00\x01\x01\x00"),
            (PromptEnd::Dismissed, b"\x0d\x01"),
            (PromptEnd::Timeout, b"\x0d\x02"),
            (PromptEnd::Withdrawn, b"\x0d\x03"),
            (PromptEnd::ClientGone, b"\x0d\x04"),
            (PromptEnd::NoClient, b"\x0d\x05"),
            (PromptEnd::CannotShow, b"\x0d\x06"),
            (PromptEnd::TooMany, b"\x0d\x07"),
            (PromptEnd::Pending, b"\x0d\x08"),
            (PromptEnd::PaneVisible, b"\x0d\x09"),
        ];
        let replies = table.into_iter();
        assert_encodings(replies.map(|(end, bytes)| (AgentReply::Prompted { end }, bytes)));
    }

    #[test]
    fn prompt_bounds_are_pinned() {
        assert_eq!(PROMPT_MS_RANGE, 1_000..=86_400_000);
        assert_eq!(MAX_PROMPT_OPTIONS, 9);
        assert_eq!(MAX_PROMPT_ID, 64);
    }

    #[test]
    fn highlight_bounds_are_pinned() {
        assert_eq!(HIGHLIGHT_MS_RANGE, 100..=10_000);
        assert_eq!(DEFAULT_HIGHLIGHT_MS, 3_000);
    }

    #[test]
    fn wait_bounds_are_pinned() {
        assert_eq!(WAIT_MS_RANGE, 1..=600_000);
        assert_eq!(DEFAULT_WAIT_TIMEOUT_MS, 30_000);
        assert_eq!(MAX_WAIT_TEXT, 65_536);
        assert_eq!(MAX_WAIT_PATTERN, 1_024);
    }

    #[test]
    fn new_request_encodings_are_frozen() {
        let tables = [
            session_requests(),
            selection_requests(),
            pane_requests(),
            message_requests(),
            read_and_input_requests(),
            wait_and_cancel_requests(),
            join_requests(),
            arrange_requests(),
            respawn_requests(),
            highlight_requests(),
        ];
        assert_encodings(tables.into_iter().flatten());
    }

    fn waited_replies() -> Table<AgentReply> {
        vec![
            (
                AgentReply::Waited {
                    ended: WaitEnd::Pattern,
                    text: "ok\n".into(),
                    cut: false,
                },
                b"\x08\x00\x03ok\n\x00",
            ),
            (
                AgentReply::Waited {
                    ended: WaitEnd::Quiet,
                    text: String::new(),
                    cut: false,
                },
                b"\x08\x01\x00\x00",
            ),
            (
                AgentReply::Waited {
                    ended: WaitEnd::Exited,
                    text: String::new(),
                    cut: false,
                },
                b"\x08\x02\x00\x00",
            ),
            (
                AgentReply::Waited {
                    ended: WaitEnd::Timeout,
                    text: String::new(),
                    cut: true,
                },
                b"\x08\x03\x00\x01",
            ),
            (
                AgentReply::Waited {
                    ended: WaitEnd::PaneClosed,
                    text: String::new(),
                    cut: false,
                },
                b"\x08\x04\x00\x00",
            ),
        ]
    }

    fn pane_replies() -> Table<AgentReply> {
        let pane = PaneInfo {
            id: 3,
            window: 1,
            session: 0,
            active: true,
            size: Size::new(80, 24),
            title: "t".into(),
            command: Some("vim".into()),
            pid: Some(300),
            history: 0,
            agent: Some(7),
            agent_label: Some("cc".into()),
            dead: false,
            dead_status: None,
            dead_signal: None,
        };
        let bare = PaneInfo {
            title: String::new(),
            command: None,
            pid: None,
            agent: None,
            agent_label: None,
            ..pane.clone()
        };
        let exited = PaneInfo {
            dead: true,
            dead_status: Some(3),
            ..bare.clone()
        };
        let killed = PaneInfo {
            dead: true,
            dead_signal: Some(9),
            ..bare.clone()
        };
        vec![
            (
                AgentReply::Panes { panes: vec![pane] },
                b"\x07\x01\x03\x01\x00\x01\x50\x18\x01t\x01\x03vim\x01\xac\x02\x00\x01\x07\x01\x02cc\x00\x00\x00",
            ),
            (
                AgentReply::Panes { panes: vec![bare] },
                b"\x07\x01\x03\x01\x00\x01\x50\x18\x00\x00\x00\x00\x00\x00\x00\x00\x00",
            ),
            (
                AgentReply::Panes {
                    panes: vec![exited, killed],
                },
                b"\x07\x02\x03\x01\x00\x01\x50\x18\x00\x00\x00\x00\x00\x00\x01\x01\x06\x00\
                  \x03\x01\x00\x01\x50\x18\x00\x00\x00\x00\x00\x00\x01\x00\x01\x12",
            ),
        ]
    }

    #[test]
    fn new_reply_encodings_are_frozen() {
        let table: Table<AgentReply> = vec![
            (AgentReply::Done, b"\x01"),
            (
                AgentReply::SessionCreated {
                    session: 1,
                    window: 2,
                    pane: 3,
                },
                b"\x02\x01\x02\x03",
            ),
            (
                AgentReply::WindowCreated { window: 4, pane: 5 },
                b"\x03\x04\x05",
            ),
            (AgentReply::Captured { text: "a\n".into() }, b"\x04\x02a\n"),
            (
                AgentReply::Sessions {
                    sessions: vec![SessionInfo {
                        id: 0,
                        name: "w".into(),
                        windows: 1,
                        attached: 2,
                    }],
                },
                b"\x05\x01\x00\x01w\x01\x02",
            ),
            (
                AgentReply::Windows {
                    windows: vec![WindowInfo {
                        id: 1,
                        session: 0,
                        index: 0,
                        name: "sh".into(),
                        active: true,
                        zoomed: false,
                        panes: 2,
                        size: Size::new(80, 24),
                    }],
                },
                b"\x06\x01\x01\x00\x00\x02sh\x01\x00\x02\x50\x18",
            ),
        ];
        let tables = [table, pane_replies(), waited_replies()];
        assert_encodings(tables.into_iter().flatten());
    }

    #[test]
    fn buffer_requests_encoding_is_frozen() {
        let table: Table<AgentRequest> = vec![
            (
                AgentRequest::SetBuffer {
                    name: Some("n".into()),
                    text: "hi".into(),
                    append: true,
                    clipboard: false,
                },
                b"\x19\x01\x01n\x02hi\x01\x00",
            ),
            (
                AgentRequest::SetBuffer {
                    name: None,
                    text: String::new(),
                    append: false,
                    clipboard: true,
                },
                b"\x19\x00\x00\x00\x01",
            ),
            (
                AgentRequest::RenameBuffer {
                    name: Some("a".into()),
                    new_name: "b".into(),
                },
                b"\x1a\x01\x01a\x01b",
            ),
            (
                AgentRequest::RenameBuffer {
                    name: None,
                    new_name: "b".into(),
                },
                b"\x1a\x00\x01b",
            ),
            (
                AgentRequest::PasteBuffer {
                    pane: Some(3),
                    name: Some("n".into()),
                    delete: true,
                    bracket: true,
                    separator: Some("\n".into()),
                },
                b"\x1b\x01\x03\x01\x01n\x01\x01\x01\x01\n",
            ),
            (
                AgentRequest::PasteBuffer {
                    pane: None,
                    name: None,
                    delete: false,
                    bracket: false,
                    separator: None,
                },
                b"\x1b\x00\x00\x00\x00\x00",
            ),
            (
                AgentRequest::DeleteBuffer {
                    name: Some("n".into()),
                },
                b"\x1c\x01\x01n",
            ),
            (AgentRequest::DeleteBuffer { name: None }, b"\x1c\x00"),
            (AgentRequest::ListBuffers, b"\x1d"),
        ];
        assert_encodings(table);
    }

    #[test]
    fn buffer_replies_encoding_is_frozen() {
        let info = BufferInfo {
            name: "n".into(),
            bytes: 300,
            automatic: false,
            agent: Some(7),
            sample: "hi".into(),
        };
        let table: Table<AgentReply> = vec![
            (
                AgentReply::BufferSet {
                    name: Some("buffer0".into()),
                    clipboard: true,
                },
                b"\x09\x01\x07buffer0\x01",
            ),
            (
                AgentReply::BufferSet {
                    name: None,
                    clipboard: false,
                },
                b"\x09\x00\x00",
            ),
            (
                AgentReply::Buffers {
                    buffers: vec![info],
                },
                b"\x0a\x01\x01n\xac\x02\x00\x01\x07\x02hi",
            ),
            (AgentReply::Buffers { buffers: vec![] }, b"\x0a\x00"),
            (
                AgentReply::Pasted {
                    typed: true,
                    output_at: Some(300),
                },
                b"\x0b\x01\x01\xac\x02",
            ),
            (
                AgentReply::Pasted {
                    typed: false,
                    output_at: None,
                },
                b"\x0b\x00\x00",
            ),
            (
                AgentReply::Typed {
                    output_at: Some(300),
                },
                b"\x0c\x01\xac\x02",
            ),
            (AgentReply::Typed { output_at: None }, b"\x0c\x00"),
        ];
        assert_encodings(table);
    }
}
