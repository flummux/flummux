//! What a command acts on: named in the agent log, and the panes whose
//! owner the own-panes policy checks.

use std::fmt;

use super::Command;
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
    /// new session, reloads the configuration or stops the server.
    /// `State::authorize` checks the owner of a [`CommandTarget::Pane`]
    /// target, except for a split, judges `ZoomPane`, whose target is a
    /// window, by the owners of the panes the zoom changes, and judges the
    /// session and window kills and renames by the owners of every pane
    /// inside.
    #[must_use]
    pub fn target(&self) -> Option<CommandTarget> {
        match self {
            Self::SendInput { pane, .. }
            | Self::SplitPane { pane, .. }
            | Self::ResizePane { pane, .. }
            | Self::KillPane { pane }
            | Self::BreakPane { pane, .. }
            | Self::ScrollPane { pane, .. } => Some(CommandTarget::Pane(*pane)),
            Self::SelectPane { window, .. }
            | Self::ZoomPane { window }
            | Self::KillWindow { window }
            | Self::RenameWindow { window, .. } => Some(CommandTarget::Window(*window)),
            Self::NewWindow { session, .. }
            | Self::SelectWindow { session, .. }
            | Self::KillSession { session }
            | Self::RenameSession { session, .. } => Some(CommandTarget::Session(*session)),
            Self::AttachClient { client, .. }
            | Self::DetachClient { client }
            | Self::ResizeClient { client, .. }
            | Self::DisplayMessage { client, .. } => Some(CommandTarget::Client(*client)),
            Self::NewSession { .. } | Self::SourceFile { .. } | Self::KillServer => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use flummux_protocol::Size;

    use super::*;
    use crate::command::{Axis, Direction, PaneTarget, WindowTarget};

    type Cases = Vec<(Command, Option<&'static str>)>;

    fn client_and_session_cases() -> Cases {
        let client = ClientId(3);
        vec![
            (
                Command::NewSession {
                    name: None,
                    command: None,
                    cwd: None,
                    size: Size::new(80, 24),
                },
                None,
            ),
            (
                Command::AttachClient {
                    client,
                    target: None,
                },
                Some("client 3"),
            ),
            (Command::DetachClient { client }, Some("client 3")),
            (
                Command::ResizeClient {
                    client,
                    size: Size::new(80, 24),
                },
                Some("client 3"),
            ),
        ]
    }

    fn pane_and_window_cases() -> Cases {
        let (pane, window, session, client) = (PaneId(2), WindowId(0), SessionId(1), ClientId(3));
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
                Command::NewWindow {
                    session,
                    command: None,
                    cwd: None,
                    focus: false,
                },
                Some("$1"),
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
            (Command::ZoomPane { window }, Some("@0")),
            (Command::KillPane { pane }, Some("%2")),
            (Command::BreakPane { pane, focus: false }, Some("%2")),
            (Command::ScrollPane { pane, lines: 1 }, Some("%2")),
            (
                Command::DisplayMessage {
                    client,
                    text: String::new(),
                },
                Some("client 3"),
            ),
            (
                Command::SourceFile {
                    path: None,
                    requester: None,
                },
                None,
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
        ]
    }

    #[test]
    fn every_command_names_its_target() {
        let cases = [
            client_and_session_cases(),
            pane_and_window_cases(),
            kill_and_rename_cases(),
        ]
        .concat();
        assert_eq!(cases.len(), 21, "one case per command");
        for (cmd, expected) in cases {
            let shown = cmd.target().map(|target| target.to_string());
            assert_eq!(shown.as_deref(), expected, "{cmd:?}");
        }
    }
}
