//! What a command acts on, as the agent log and the confirmation prompts name
//! it.

use std::fmt;

use super::{Command, PaneScope, WindowScope};
use crate::model::{ClientId, PaneId, SessionId, WindowId};

/// The one object a command acts on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandTarget {
    /// A pane.
    Pane(PaneId),
    /// A window.
    Window(WindowId),
    /// A session.
    Session(SessionId),
    /// A client.
    Client(ClientId),
}

impl fmt::Display for CommandTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pane(id) => id.fmt(f),
            Self::Window(id) => id.fmt(f),
            Self::Session(id) => id.fmt(f),
            Self::Client(id) => id.fmt(f),
        }
    }
}

impl Command {
    /// The object this command acts on; `None` for a command that makes a
    /// new session, reloads the configuration, stops the server, lists
    /// everything or what agents did, acts on paste buffers alone, asks a
    /// person a question or reports the state of the agent that runs it. A
    /// listing names the session or window whose contents it lists, and a
    /// paste the pane it types into.
    /// The policy does not go by it: `Command::checks` says what a command is
    /// judged on.
    #[must_use]
    pub fn target(&self) -> Option<CommandTarget> {
        match self {
            Self::SendInput { pane, .. }
            | Self::SplitPane { pane, .. }
            | Self::ResizePane { pane, .. }
            | Self::KillPane { pane }
            | Self::BreakPane { pane, .. }
            | Self::JoinPane { pane, .. }
            | Self::SwapPane { pane, .. }
            | Self::RespawnPane { pane, .. }
            | Self::HighlightPane { pane, .. }
            | Self::ScrollPane { pane, .. }
            | Self::EnterCopyMode { pane, .. }
            | Self::CopyModeAction { pane, .. }
            | Self::CopyModeAt { pane, .. }
            | Self::CopyModeSearch { pane, .. }
            | Self::CapturePane { pane, .. }
            | Self::WaitPane { pane, .. }
            | Self::PasteBuffer { pane, .. } => Some(CommandTarget::Pane(*pane)),
            Self::SelectPane { window, .. }
            | Self::ZoomPane { window, .. }
            | Self::SelectLayout { window, .. }
            | Self::RotateWindow { window, .. }
            | Self::KillWindow { window }
            | Self::RenameWindow { window, .. } => Some(CommandTarget::Window(*window)),
            Self::NewWindow { session, .. }
            | Self::SelectWindow { session, .. }
            | Self::KillSession { session }
            | Self::RenameSession { session, .. }
            | Self::SetOption { session, .. }
            | Self::HasSession { session } => Some(CommandTarget::Session(*session)),
            Self::AttachClient { client, .. }
            | Self::DetachClient { client, .. }
            | Self::ResizeClient { client, .. }
            | Self::DisplayMessage { client, .. }
            | Self::SwitchClient { client, .. }
            | Self::ChooseTree { client, .. }
            | Self::DisplayPanes { client } => Some(CommandTarget::Client(*client)),
            Self::ListWindows { scope } => scope.target(),
            Self::ListPanes { scope, .. } => scope.target(),
            Self::NewSession { .. }
            | Self::SourceFile { .. }
            | Self::KillServer
            | Self::ListSessions
            | Self::ListAgentActivity { .. }
            | Self::SetBuffer { .. }
            | Self::RenameBuffer { .. }
            | Self::DeleteBuffer { .. }
            | Self::ListBuffers
            | Self::PromptUser(_)
            | Self::ReportState { .. } => None,
        }
    }
}

impl WindowScope {
    /// The session a listing of these windows names, if it names one.
    fn target(self) -> Option<CommandTarget> {
        match self {
            WindowScope::Session(session) => Some(CommandTarget::Session(session)),
            WindowScope::All => None,
        }
    }
}

impl PaneScope {
    /// The pane, window or session a listing of these panes names, if it
    /// names one.
    fn target(self) -> Option<CommandTarget> {
        match self {
            PaneScope::Pane(pane) => Some(CommandTarget::Pane(pane)),
            PaneScope::Window(window) => Some(CommandTarget::Window(window)),
            PaneScope::Session(session) => Some(CommandTarget::Session(session)),
            PaneScope::All => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::floating::question::tests::asks;
    use flummux_protocol::{ReportedState, Size};

    use super::*;
    use crate::command::{
        Axis, CaptureRange, Direction, LayoutChoice, MessageOverrides, PaneFields, PaneScope,
        PaneTarget, WaitFor, WindowScope, WindowTarget,
    };
    use crate::start_dir::StartDir;

    type Cases = Vec<(Command, Option<&'static str>)>;

    fn client_and_session_cases() -> Cases {
        let client = ClientId(3);
        vec![
            (
                Command::NewSession {
                    name: None,
                    command: None,
                    cwd: StartDir::Remembered(None),
                    size: Size::new(80, 24),
                },
                None,
            ),
            (
                Command::AttachClient {
                    client,
                    session: SessionId(0),
                },
                Some("client 3"),
            ),
            (
                Command::DetachClient { client, from: None },
                Some("client 3"),
            ),
            (
                Command::NewWindow {
                    session: SessionId(1),
                    index: None,
                    command: None,
                    cwd: None,
                    focus: false,
                },
                Some("$1"),
            ),
            (
                Command::DisplayMessage {
                    client,
                    text: String::new().into(),
                    overrides: MessageOverrides::default(),
                },
                Some("client 3"),
            ),
            (Command::DisplayPanes { client }, Some("client 3")),
            (
                Command::ResizeClient {
                    client,
                    size: Size::new(80, 24),
                },
                Some("client 3"),
            ),
            (
                Command::SwitchClient {
                    client,
                    table: "t".into(),
                },
                Some("client 3"),
            ),
            (
                Command::ChooseTree {
                    client,
                    options: crate::command::tree_options(None),
                },
                Some("client 3"),
            ),
        ]
    }

    fn copy_mode_cases() -> Cases {
        let pane = PaneId(2);
        vec![
            (
                Command::EnterCopyMode {
                    pane,
                    page_up: true,
                    exit_at_bottom: true,
                },
                Some("%2"),
            ),
            (
                Command::CopyModeAction {
                    pane,
                    action: crate::copy::CopyAction::Cancel,
                    count: 1,
                    clipboard: None,
                },
                Some("%2"),
            ),
            (
                Command::CopyModeAt {
                    pane,
                    col: 0,
                    row: 0,
                    then: crate::copy::AtCell::Move,
                },
                Some("%2"),
            ),
            (
                Command::CopyModeSearch {
                    pane,
                    search: crate::copy::CopySearch::Reverse,
                    count: 1,
                },
                Some("%2"),
            ),
        ]
    }

    fn pane_and_window_cases() -> Cases {
        let (pane, window, session) = (PaneId(2), WindowId(0), SessionId(1));
        vec![
            (
                Command::SendInput {
                    pane,
                    bytes: vec![],
                    typed: true,
                },
                Some("%2"),
            ),
            (
                Command::SplitPane {
                    pane,
                    axis: Axis::LeftRight,
                    command: None,
                    cwd: None,
                    focus: false,
                },
                Some("%2"),
            ),
            (
                Command::SelectWindow {
                    session,
                    target: WindowTarget::Next,
                },
                Some("$1"),
            ),
            (
                Command::SelectPane {
                    window,
                    origin: None,
                    target: PaneTarget::Next,
                },
                Some("@0"),
            ),
            (
                Command::ResizePane {
                    pane,
                    direction: Direction::Up,
                    cells: 1,
                },
                Some("%2"),
            ),
            (Command::ZoomPane { window, pane: None }, Some("@0")),
            (Command::KillPane { pane }, Some("%2")),
            (
                Command::BreakPane {
                    pane,
                    to: None,
                    focus: false,
                },
                Some("%2"),
            ),
            (
                Command::JoinPane {
                    pane,
                    beside: PaneId(0),
                    axis: Axis::LeftRight,
                    focus: false,
                },
                Some("%2"),
            ),
            (Command::ScrollPane { pane, lines: 1 }, Some("%2")),
            (
                Command::SourceFile {
                    path: None,
                    requester: None,
                },
                None,
            ),
        ]
    }

    fn pane_action_cases() -> Cases {
        vec![
            (
                Command::RespawnPane {
                    pane: PaneId(2),
                    kill: false,
                    command: None,
                    cwd: None,
                },
                Some("%2"),
            ),
            (
                Command::HighlightPane {
                    pane: PaneId(2),
                    duration_ms: None,
                },
                Some("%2"),
            ),
        ]
    }

    fn kill_and_rename_cases() -> Cases {
        let (session, window) = (SessionId(0), WindowId(1));
        vec![
            (Command::KillSession { session }, Some("$0")),
            (Command::KillWindow { window }, Some("@1")),
            (
                Command::RenameSession {
                    session,
                    name: "a".into(),
                },
                Some("$0"),
            ),
            (
                Command::RenameWindow {
                    window,
                    name: "a".into(),
                },
                Some("@1"),
            ),
            (Command::KillServer, None),
            (Command::PromptUser(asks(&["a"])), None),
            (
                Command::ReportState {
                    state: ReportedState::Working,
                },
                None,
            ),
            (
                Command::SetOption {
                    session,
                    name: "@x".into(),
                    value: None,
                },
                Some("$0"),
            ),
        ]
    }

    fn arrange_cases() -> Cases {
        let window = WindowId(0);
        vec![
            (
                Command::SelectLayout {
                    window,
                    choice: LayoutChoice::Next,
                },
                Some("@0"),
            ),
            (
                Command::SwapPane {
                    pane: PaneId(1),
                    with: PaneId(2),
                    focus: true,
                },
                Some("%1"),
            ),
            (Command::RotateWindow { window, down: true }, Some("@0")),
        ]
    }

    fn read_cases() -> Cases {
        let (window, session) = (WindowId(0), SessionId(1));
        let windows = |scope| Command::ListWindows { scope };
        let panes = |scope| Command::ListPanes {
            scope,
            fields: PaneFields::ALL,
        };
        vec![
            (Command::ListSessions, None),
            (windows(WindowScope::Session(session)), Some("$1")),
            (windows(WindowScope::All), None),
            (panes(PaneScope::Window(window)), Some("@0")),
            (panes(PaneScope::Session(session)), Some("$1")),
            (panes(PaneScope::All), None),
            (Command::HasSession { session }, Some("$1")),
            (
                Command::CapturePane {
                    pane: PaneId(2),
                    range: CaptureRange::default(),
                    escapes: false,
                },
                Some("%2"),
            ),
            (
                Command::WaitPane {
                    pane: PaneId(2),
                    until: WaitFor::from_wire(None, None, true, 1_000, None).expect("in bounds"),
                },
                Some("%2"),
            ),
        ]
    }

    fn buffer_cases() -> Cases {
        vec![
            (
                Command::SetBuffer {
                    name: Some("n".into()),
                    text: "x".into(),
                    append: false,
                    clipboard: Some(ClientId(3)),
                    shown: None,
                    pin: None,
                },
                None,
            ),
            (
                Command::RenameBuffer {
                    name: None,
                    new_name: "n".into(),
                    pin: None,
                },
                None,
            ),
            (
                Command::DeleteBuffer {
                    name: None,
                    pin: None,
                },
                None,
            ),
            (Command::ListBuffers, None),
            (
                Command::ListAgentActivity {
                    agent: None,
                    refused: false,
                },
                None,
            ),
            (
                Command::PasteBuffer {
                    pane: PaneId(2),
                    name: None,
                    delete: true,
                    bracket: true,
                    separator: "\r".into(),
                    raw: false,
                    shown: None,
                    pin: None,
                },
                Some("%2"),
            ),
        ]
    }

    #[test]
    fn every_command_names_its_target() {
        let cases = [
            client_and_session_cases(),
            pane_and_window_cases(),
            pane_action_cases(),
            copy_mode_cases(),
            kill_and_rename_cases(),
            arrange_cases(),
            read_cases(),
            buffer_cases(),
        ]
        .concat();
        assert_eq!(cases.len(), 52, "one case per command and scope");

        for (cmd, expected) in cases {
            let shown = cmd.target().map(|target| target.to_string());
            assert_eq!(shown.as_deref(), expected, "{cmd:?}");
        }
    }
}
