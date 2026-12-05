//! The capabilities the agent policy checks: [`CommandKind`] and the kind of
//! each [`Command`].

use std::fmt;

use super::Command;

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
    /// or a focusing [`Command::NewWindow`] or [`Command::BreakPane`].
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
            .find(|kind| kind.name() == name)
    }

    /// The name `[agents]`, denials and warnings use.
    const fn name(self) -> &'static str {
        match self {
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
        }
    }
}

impl fmt::Display for CommandKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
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

#[cfg(test)]
mod tests {
    use flummux_protocol::Size;

    use super::*;
    use crate::command::{Axis, Direction, PaneTarget, WindowTarget};
    use crate::model::{ClientId, PaneId, SessionId, WindowId};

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
}
