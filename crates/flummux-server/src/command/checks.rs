//! Everything the agent policy is asked about each command.

use super::{Command, CommandKind};
use crate::copy::CopyAction;
use crate::model::{ClientId, PaneId, SessionId, WindowId};
use crate::session_options::turns_on_destroy_unattached;

/// One question a command puts to the policy. It says what the command does,
/// not whether an actor may do it: `State::authorize` looks up whether the
/// check applies now and who made what it is judged on, then asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Check<'a> {
    /// This kind, judged on this subject; `None` when the kind does not
    /// depend on who made it.
    Kind(CommandKind, Option<Subject<'a>>),
    /// `pane.zoom` on the zoomed pane of this window, if it is zoomed.
    Unzoom(WindowId),
    /// `pane.zoom` on the zoomed pane of the window this pane is in, if that
    /// window is zoomed.
    UnzoomAround(PaneId),
    /// `pane.kill` on this pane, if its program runs or is starting:
    /// stopping it is what `kill-pane` does to the program.
    Stop(PaneId),
    /// `session.kill` on the session this client shows, if
    /// `destroy-unattached` is on for it: leaving it may end it.
    Leave(ClientId),
    /// [`Check::Leave`], unless the client already shows the session it is
    /// moved to. A session that does not exist counts as a move away.
    MoveTo(ClientId, SessionId),
    /// This kind on the buffer a paste of this name types; nothing when no
    /// buffer is named and there is none to paste.
    Paste(CommandKind, Option<&'a str>),
    /// The most panes one agent may own.
    PaneLimit,
    /// The most highlights one agent may start a minute.
    HighlightRate,
}

/// What a kind is judged on: an agent may do some kinds only to what it made
/// itself. Something that does not exist counts as a person's, unless a
/// variant says otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Subject<'a> {
    /// This pane.
    Pane(PaneId),
    /// Both of these panes.
    Panes(PaneId, PaneId),
    /// Every pane of this window.
    Window(WindowId),
    /// Every pane of every window of this session.
    Session(SessionId),
    /// The panes that zooming this window, on this pane or else its active
    /// one, or unzooming it changes.
    Zoom(WindowId, Option<PaneId>),
    /// The paste buffer of this name, or the newest automatic one.
    Buffer(Option<&'a str>),
    /// The paste buffer a `set-buffer` writes. A name no buffer has is the
    /// actor's own.
    Written {
        /// The buffer's name; an automatic buffer when `None`.
        name: Option<&'a str>,
        /// Whether the text is added to the end of the buffer.
        append: bool,
    },
    /// The paste buffer a rename renames, and the one it replaces, if any.
    Renamed {
        /// The buffer renamed; the newest automatic one when `None`.
        name: Option<&'a str>,
        /// Its new name, which the replaced buffer has.
        new_name: &'a str,
    },
    /// Every paste buffer. When there is none, the actor's own.
    Buffers,
}

impl Command {
    /// Everything the policy is asked about this command, in the order it is
    /// asked: its own kind, the focus moves it makes, then whatever else it
    /// does. The one place that decides which checks a command needs.
    pub(crate) fn checks(&self) -> Vec<Check<'_>> {
        let focus = self.focus_kinds().iter();
        std::iter::once(Check::Kind(self.kind(), self.judged_on()))
            .chain(focus.map(|&kind| Check::Kind(kind, None)))
            .chain(self.also())
            .collect()
    }

    /// What this command's own kind is judged on; `None` when the kind does
    /// not depend on who made it. The match names every command, so a new one
    /// compiles only once this is answered for it.
    #[deny(
        clippy::wildcard_enum_match_arm,
        reason = "a command missing here would run with a check skipped"
    )]
    fn judged_on(&self) -> Option<Subject<'_>> {
        Some(match self {
            Command::SendInput { pane, .. }
            | Command::ResizePane { pane, .. }
            | Command::KillPane { pane }
            | Command::BreakPane { pane, .. }
            | Command::JoinPane { pane, .. }
            | Command::RespawnPane { pane, .. }
            | Command::HighlightPane { pane, .. }
            | Command::ScrollPane { pane, .. }
            | Command::CapturePane { pane, .. }
            | Command::WaitPane { pane, .. }
            | Command::PasteBuffer { pane, .. }
            | Command::EnterCopyMode { pane, .. }
            | Command::CopyModeAction { pane, .. }
            | Command::CopyModeAt { pane, .. }
            | Command::CopyModeSearch { pane, .. } => Subject::Pane(*pane),
            Command::SwapPane { pane, with, .. } => Subject::Panes(*pane, *with),
            Command::ZoomPane { window, pane } => Subject::Zoom(*window, *pane),
            Command::SelectLayout { window, .. }
            | Command::RotateWindow { window, .. }
            | Command::KillWindow { window }
            | Command::RenameWindow { window, .. } => Subject::Window(*window),
            Command::KillSession { session }
            | Command::RenameSession { session, .. }
            | Command::SetOption { session, .. } => Subject::Session(*session),
            Command::SetBuffer { name, append, .. } => Subject::Written {
                name: name.as_deref(),
                append: *append,
            },
            Command::RenameBuffer { name, new_name, .. } => Subject::Renamed {
                name: name.as_deref(),
                new_name,
            },
            Command::DeleteBuffer { name, .. } => Subject::Buffer(name.as_deref()),
            Command::ListBuffers => Subject::Buffers,
            Command::NewSession { .. }
            | Command::NewWindow { .. }
            | Command::SplitPane { .. }
            | Command::AttachClient { .. }
            | Command::DetachClient { .. }
            | Command::ResizeClient { .. }
            | Command::SwitchClient { .. }
            | Command::DisplayMessage { .. }
            | Command::DisplayPanes { .. }
            | Command::ChooseTree { .. }
            | Command::SourceFile { .. }
            | Command::KillServer
            | Command::SelectWindow { .. }
            | Command::SelectPane { .. }
            | Command::ListSessions
            | Command::ListAgentActivity { .. }
            | Command::ListWindows { .. }
            | Command::ListPanes { .. }
            | Command::HasSession { .. }
            | Command::PromptUser(_)
            | Command::ReportState { .. } => return None,
        })
    }

    /// What this command does besides its own kind and moving focus. A
    /// copy-mode search tells whether the pane's history holds its text, so
    /// it reads the pane. The match names every command, so a new one
    /// compiles only once this is answered for it.
    #[deny(
        clippy::wildcard_enum_match_arm,
        reason = "a command missing here would run with a check skipped"
    )]
    fn also(&self) -> Vec<Check<'_>> {
        match self {
            Command::NewSession { .. } | Command::NewWindow { .. } => vec![Check::PaneLimit],
            Command::SplitPane { pane, .. } => vec![Check::UnzoomAround(*pane), Check::PaneLimit],
            Command::ResizePane { pane, .. }
            | Command::KillPane { pane }
            | Command::BreakPane { pane, .. }
            | Command::SwapPane { pane, .. } => vec![Check::UnzoomAround(*pane)],
            Command::JoinPane { pane, beside, .. } => {
                vec![Check::UnzoomAround(*pane), Check::UnzoomAround(*beside)]
            }
            Command::SelectLayout { window, .. } | Command::RotateWindow { window, .. } => {
                vec![Check::Unzoom(*window)]
            }
            Command::RespawnPane {
                pane, kill: true, ..
            } => vec![Check::Stop(*pane)],
            Command::HighlightPane { .. } => vec![Check::HighlightRate],
            Command::AttachClient { client, session } => vec![Check::MoveTo(*client, *session)],
            Command::DetachClient { client, .. } => vec![Check::Leave(*client)],
            Command::SetOption {
                session,
                name,
                value,
            } => ending(*session, name, value.as_deref()),
            Command::SetBuffer { clipboard, .. } => asked([clipboard.map(|_| CLIPBOARD)]),
            Command::PasteBuffer { name, delete, .. } => pasting(name.as_deref(), *delete),
            Command::CopyModeAction {
                action, clipboard, ..
            } => copying(*action, clipboard.is_some()),
            Command::CopyModeSearch { pane, .. } => {
                vec![Check::Kind(
                    CommandKind::CapturePane,
                    Some(Subject::Pane(*pane)),
                )]
            }
            Command::RespawnPane { kill: false, .. }
            | Command::ResizeClient { .. }
            | Command::SwitchClient { .. }
            | Command::DisplayMessage { .. }
            | Command::DisplayPanes { .. }
            | Command::ChooseTree { .. }
            | Command::SourceFile { .. }
            | Command::KillServer
            | Command::KillSession { .. }
            | Command::RenameSession { .. }
            | Command::SelectWindow { .. }
            | Command::ZoomPane { .. }
            | Command::KillWindow { .. }
            | Command::RenameWindow { .. }
            | Command::SendInput { .. }
            | Command::SelectPane { .. }
            | Command::ScrollPane { .. }
            | Command::ListSessions
            | Command::ListAgentActivity { .. }
            | Command::ListWindows { .. }
            | Command::ListPanes { .. }
            | Command::HasSession { .. }
            | Command::CapturePane { .. }
            | Command::WaitPane { .. }
            | Command::RenameBuffer { .. }
            | Command::DeleteBuffer { .. }
            | Command::ListBuffers
            | Command::EnterCopyMode { .. }
            | Command::CopyModeAt { .. }
            | Command::PromptUser(_)
            | Command::ReportState { .. } => Vec::new(),
        }
    }
}

/// Setting a client's host clipboard.
const CLIPBOARD: Check<'static> = Check::Kind(CommandKind::ClientClipboard, None);

/// What setting `session`'s option `name` to `value` does besides: turning
/// `destroy-unattached` on may end the session, as `kill-session` does.
fn ending(session: SessionId, name: &str, value: Option<&str>) -> Vec<Check<'static>> {
    let end = Check::Kind(CommandKind::KillSession, Some(Subject::Session(session)));
    asked([turns_on_destroy_unattached(name, value).then_some(end)])
}

/// What pasting the buffer `name` does besides typing: it reads the buffer,
/// and with `delete` changes it.
fn pasting(name: Option<&str>, delete: bool) -> Vec<Check<'_>> {
    asked([
        Some(Check::Paste(CommandKind::BufferRead, name)),
        delete.then_some(Check::Paste(CommandKind::BufferWrite, name)),
    ])
}

/// What `action` does besides working copy mode: a copy needs what a
/// `set-buffer` of its text needs, into a new automatic buffer or appended to
/// the newest, and with `clipboard` a client's clipboard too.
fn copying(action: CopyAction, clipboard: bool) -> Vec<Check<'static>> {
    let Some(what) = action.copies() else {
        return Vec::new();
    };
    let written = Subject::Written {
        name: None,
        append: what.append(),
    };
    asked([
        Some(Check::Kind(CommandKind::BufferWrite, Some(written))),
        clipboard.then_some(CLIPBOARD),
    ])
}

/// The checks of `checks` that a command needs, in order.
fn asked<const N: usize>(checks: [Option<Check<'_>>; N]) -> Vec<Check<'_>> {
    checks.into_iter().flatten().collect()
}
