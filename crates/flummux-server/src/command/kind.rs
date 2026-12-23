//! The capabilities the agent policy checks: [`CommandKind`] and the kind of
//! each [`Command`].

use std::fmt;

use super::Command;
use crate::policy::Access;

/// Defines [`CommandKind`] from one table: each row is a kind's doc, its
/// variant, its name and its default [`Access`] class. The variant names the
/// [`Command`] variant of that kind, unless the row lists in parentheses the
/// commands that share it. The rows after `@side:` are kinds no command has as
/// its own, which are only ever checked beside a command's own kind.
macro_rules! command_kinds {
    ($(
        $(#[doc = $doc:literal])*
        $kind:ident $(($($command:ident),+))? => $name:literal, $access:ident;
    )*
    @side: $(
        $(#[doc = $side_doc:literal])*
        $side:ident => $side_name:literal, $side_access:ident;
    )*) => {
        /// The capability a [`Command`] exercises, which the agent policy
        /// checks.
        ///
        /// Several commands, keys and side effects can share a kind, and one
        /// command can need two. The [`Display`](fmt::Display) name
        /// (`object.verb`) is how `[agents]`, denials and warnings spell it;
        /// `docs/configuration.md` maps commands to kinds.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum CommandKind {
            $($(#[doc = $doc])* $kind,)*
            $($(#[doc = $side_doc])* $side,)*
        }

        impl CommandKind {
            /// Every kind, in declaration order.
            pub const ALL: [CommandKind; [$(CommandKind::$kind,)* $(CommandKind::$side,)*].len()] =
                [$(CommandKind::$kind,)* $(CommandKind::$side,)*];

            /// The name `[agents]`, denials and warnings use.
            const fn name(self) -> &'static str {
                match self {
                    $(CommandKind::$kind => $name,)*
                    $(CommandKind::$side => $side_name,)*
                }
            }

            /// What an agent may do with this kind when the config says
            /// nothing about it. The only place a kind's class is written.
            pub(crate) const fn access(self) -> Access {
                match self {
                    $(CommandKind::$kind => Access::$access,)*
                    $(CommandKind::$side => Access::$side_access,)*
                }
            }
        }

        impl Command {
            /// The kind of this command.
            #[must_use]
            pub fn kind(&self) -> CommandKind {
                match self {
                    $(kind_commands!($kind $(($($command),+))?) => CommandKind::$kind,)*
                }
            }
        }
    };
}

/// The pattern for the commands of a [`command_kinds!`] row: the [`Command`]
/// variant named like the kind, or the commands the row lists.
macro_rules! kind_commands {
    ($kind:ident) => {
        Command::$kind { .. }
    };
    ($kind:ident ($($command:ident),+)) => {
        $(Command::$command { .. })|+
    };
}

command_kinds! {
    /// [`Command::NewSession`].
    NewSession => "session.new", Safe;
    /// [`Command::AttachClient`].
    AttachClient => "client.attach", Dangerous;
    /// [`Command::DetachClient`].
    DetachClient => "client.detach", Dangerous;
    /// [`Command::ResizeClient`].
    ResizeClient => "client.resize", Dangerous;
    /// Typing into a pane: [`Command::SendInput`] and
    /// [`Command::PasteBuffer`].
    SendInput(SendInput, PasteBuffer) => "pane.input", Input;
    /// [`Command::SplitPane`].
    SplitPane => "pane.split", Safe;
    /// [`Command::NewWindow`].
    NewWindow => "window.new", Safe;
    /// Moving a window's focus to another pane: [`Command::SelectPane`], a
    /// focusing [`Command::SplitPane`], [`Command::JoinPane`] or
    /// [`Command::SwapPane`], or [`Command::RotateWindow`].
    SelectPane => "pane.focus", Dangerous;
    /// Moving a session's focus to another window: [`Command::SelectWindow`],
    /// or a focusing [`Command::NewWindow`], [`Command::BreakPane`] or
    /// [`Command::JoinPane`].
    SelectWindow => "window.focus", Dangerous;
    /// [`Command::ResizePane`].
    ResizePane => "pane.resize", OwnPanes;
    /// [`Command::ZoomPane`], or the unzoom a split, resize, kill, break,
    /// join, layout, swap or rotation does in a zoomed window.
    ZoomPane => "pane.zoom", OwnPanes;
    /// [`Command::KillPane`].
    KillPane => "pane.kill", OwnPanes;
    /// [`Command::BreakPane`].
    BreakPane => "pane.break", OwnPanes;
    /// [`Command::ScrollPane`], and copy mode: [`Command::EnterCopyMode`],
    /// [`Command::CopyModeAction`] and [`Command::CopyModeSearch`], and the
    /// mouse's [`Command::CopyModeAt`].
    ScrollPane(ScrollPane, EnterCopyMode, CopyModeAction, CopyModeSearch, CopyModeAt) => "pane.scroll", OwnPanes;
    /// Drawing on a client's screen: [`Command::DisplayMessage`],
    /// [`Command::DisplayPanes`] and [`Command::ChooseTree`].
    DisplayMessage(DisplayMessage, DisplayPanes, ChooseTree) => "client.message", Dangerous;
    /// [`Command::SourceFile`].
    SourceFile => "config.reload", ConfirmOnly;
    /// [`Command::KillSession`].
    KillSession => "session.kill", OwnPanes;
    /// [`Command::KillWindow`].
    KillWindow => "window.kill", OwnPanes;
    /// [`Command::RenameSession`].
    RenameSession => "session.rename", OwnPanes;
    /// [`Command::RenameWindow`].
    RenameWindow => "window.rename", OwnPanes;
    /// [`Command::KillServer`].
    KillServer => "server.kill", Dangerous;
    /// Reading what the server has: [`Command::ListSessions`],
    /// [`Command::ListWindows`], [`Command::ListPanes`] and
    /// [`Command::HasSession`].
    ServerList(ListSessions, ListWindows, ListPanes, HasSession) => "server.list", Safe;
    /// Reading a pane's output: [`Command::CapturePane`] and
    /// [`Command::WaitPane`].
    CapturePane(CapturePane, WaitPane) => "pane.read", OwnPanes;
    /// [`Command::SwitchClient`].
    SwitchClient => "client.switch", Dangerous;
    /// Changing a paste buffer: [`Command::SetBuffer`],
    /// [`Command::RenameBuffer`] and [`Command::DeleteBuffer`]. Also checked
    /// for a [`Command::PasteBuffer`] that deletes what it pasted.
    BufferWrite(SetBuffer, RenameBuffer, DeleteBuffer) => "buffer.write", OwnPanes;
    /// Reading paste buffers: [`Command::ListBuffers`], and the buffer a
    /// [`Command::PasteBuffer`] types.
    BufferRead(ListBuffers) => "buffer.read", OwnPanes;
    /// [`Command::JoinPane`].
    JoinPane => "pane.join", OwnPanes;
    /// Rearranging every pane of a window: [`Command::SelectLayout`] and
    /// [`Command::RotateWindow`].
    WindowLayout(SelectLayout, RotateWindow) => "window.layout", OwnPanes;
    /// [`Command::SwapPane`].
    SwapPane => "pane.swap", OwnPanes;
    /// [`Command::RespawnPane`].
    RespawnPane => "pane.respawn", OwnPanes;
    /// [`Command::HighlightPane`].
    HighlightPane => "pane.highlight", OwnPanes;
    /// [`Command::SetOption`].
    SetOption => "session.option", OwnPanes;
    /// [`Command::PromptUser`].
    PromptUser => "client.prompt", Dangerous;
    @side:
    /// Setting a client's host clipboard, which a [`Command::SetBuffer`]
    /// with a clipboard client does besides writing its buffer.
    ClientClipboard => "client.clipboard", Dangerous;
}

impl CommandKind {
    /// The kind whose [`Display`](fmt::Display) name is `name`.
    #[must_use]
    pub fn from_name(name: &str) -> Option<CommandKind> {
        CommandKind::ALL
            .into_iter()
            .find(|kind| kind.name() == name)
    }

    /// Whether an agent may run this kind when `[agents]` says nothing about
    /// it, at least on the panes, windows, sessions and paste buffers it
    /// created: the kinds `deny` can take away. `pane.input`, which
    /// `[agents] input` governs, is not one.
    #[must_use]
    pub fn allowed_by_default(self) -> bool {
        matches!(self.access(), Access::Safe | Access::OwnPanes)
    }
}

impl fmt::Display for CommandKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl Command {
    /// The focus moves this command makes besides its own change, which the
    /// actor needs permission for as well. The match names every command, so
    /// a new one compiles only once this is answered for it.
    #[must_use]
    #[deny(
        clippy::wildcard_enum_match_arm,
        reason = "a command missing here would run with a check skipped"
    )]
    pub fn focus_kinds(&self) -> &'static [CommandKind] {
        match self {
            Command::SwapPane { pane, with, focus } if *focus && pane != with => {
                &[CommandKind::SelectPane]
            }
            Command::SplitPane { focus: true, .. } | Command::RotateWindow { .. } => {
                &[CommandKind::SelectPane]
            }
            Command::NewWindow { focus: true, .. } | Command::BreakPane { focus: true, .. } => {
                &[CommandKind::SelectWindow]
            }
            Command::JoinPane { focus: true, .. } => {
                &[CommandKind::SelectPane, CommandKind::SelectWindow]
            }
            Command::SplitPane { focus: false, .. }
            | Command::NewWindow { focus: false, .. }
            | Command::BreakPane { focus: false, .. }
            | Command::JoinPane { focus: false, .. }
            | Command::SwapPane { .. }
            | Command::NewSession { .. }
            | Command::AttachClient { .. }
            | Command::DetachClient { .. }
            | Command::ResizeClient { .. }
            | Command::SwitchClient { .. }
            | Command::DisplayMessage { .. }
            | Command::DisplayPanes { .. }
            | Command::ChooseTree { .. }
            | Command::SourceFile { .. }
            | Command::KillServer
            | Command::KillSession { .. }
            | Command::RenameSession { .. }
            | Command::SetOption { .. }
            | Command::PromptUser(_)
            | Command::SelectWindow { .. }
            | Command::ZoomPane { .. }
            | Command::SelectLayout { .. }
            | Command::KillWindow { .. }
            | Command::RenameWindow { .. }
            | Command::SendInput { .. }
            | Command::SelectPane { .. }
            | Command::ResizePane { .. }
            | Command::KillPane { .. }
            | Command::RespawnPane { .. }
            | Command::HighlightPane { .. }
            | Command::ScrollPane { .. }
            | Command::ListSessions
            | Command::ListWindows { .. }
            | Command::ListPanes { .. }
            | Command::HasSession { .. }
            | Command::CapturePane { .. }
            | Command::WaitPane { .. }
            | Command::SetBuffer { .. }
            | Command::RenameBuffer { .. }
            | Command::DeleteBuffer { .. }
            | Command::ListBuffers
            | Command::PasteBuffer { .. }
            | Command::EnterCopyMode { .. }
            | Command::CopyModeAction { .. }
            | Command::CopyModeAt { .. }
            | Command::CopyModeSearch { .. } => &[],
        }
    }
}

#[cfg(test)]
mod tests {
    use flummux_protocol::Size;

    use super::*;
    use crate::command::{
        Axis, CaptureRange, Direction, LayoutChoice, MessageOverrides, PaneFields, PaneScope,
        PaneTarget, WaitFor, WindowScope, WindowTarget,
    };
    use crate::model::{ClientId, PaneId, SessionId, WindowId};
    use crate::start_dir::StartDir;

    #[test]
    fn kind_matches_variant() {
        let size = Size::new(80, 24);
        let client = ClientId(1);
        let cases = [
            (
                Command::NewSession {
                    name: None,
                    command: None,
                    cwd: StartDir::Remembered(None),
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
            (
                Command::DetachClient { client, from: None },
                CommandKind::DetachClient,
            ),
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
            (join(true), CommandKind::JoinPane),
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

    #[test]
    fn copy_mode_is_scrolling_a_pane() {
        let cases = [
            (
                Command::EnterCopyMode {
                    pane: PaneId(0),
                    page_up: false,
                    exit_at_bottom: false,
                },
                CommandKind::ScrollPane,
            ),
            (
                Command::CopyModeAction {
                    pane: PaneId(0),
                    action: crate::copy::CopyAction::Cancel,
                    count: 1,
                    clipboard: None,
                },
                CommandKind::ScrollPane,
            ),
            (
                Command::CopyModeAt {
                    pane: PaneId(0),
                    col: 0,
                    row: 0,
                    then: crate::copy::AtCell::Move,
                },
                CommandKind::ScrollPane,
            ),
            (
                Command::CopyModeSearch {
                    pane: PaneId(0),
                    search: crate::copy::CopySearch::Again,
                    count: 1,
                },
                CommandKind::ScrollPane,
            ),
        ];
        for (command, kind) in cases {
            assert_eq!(command.kind(), kind, "{command:?}");
            assert_eq!(kind.to_string(), "pane.scroll");
        }
    }

    #[test]
    fn kind_of_kill_and_rename_commands() {
        let cases = [
            (
                Command::KillSession {
                    session: SessionId(0),
                },
                CommandKind::KillSession,
            ),
            (
                Command::KillWindow {
                    window: WindowId(0),
                },
                CommandKind::KillWindow,
            ),
            (
                Command::RenameSession {
                    session: SessionId(0),
                    name: "a".into(),
                },
                CommandKind::RenameSession,
            ),
            (
                Command::RenameWindow {
                    window: WindowId(0),
                    name: "a".into(),
                },
                CommandKind::RenameWindow,
            ),
            (Command::KillServer, CommandKind::KillServer),
            (
                Command::SwitchClient {
                    client: ClientId(1),
                    table: "t".into(),
                },
                CommandKind::SwitchClient,
            ),
        ];
        for (command, kind) in cases {
            assert_eq!(command.kind(), kind);
        }
    }

    #[test]
    fn rotating_and_swapping_to_the_target_move_focus() {
        let swap = |focus| Command::SwapPane {
            pane: PaneId(0),
            with: PaneId(1),
            focus,
        };
        let rotate = Command::RotateWindow {
            window: WindowId(0),
            down: true,
        };
        let layout = Command::SelectLayout {
            window: WindowId(0),
            choice: LayoutChoice::Reapply,
        };
        assert_eq!(swap(true).focus_kinds(), [CommandKind::SelectPane]);
        assert_eq!(swap(false).focus_kinds(), []);
        let with_itself = Command::SwapPane {
            pane: PaneId(1),
            with: PaneId(1),
            focus: true,
        };
        assert_eq!(with_itself.focus_kinds(), []);
        assert_eq!(rotate.focus_kinds(), [CommandKind::SelectPane]);
        assert_eq!(layout.focus_kinds(), []);
    }

    #[test]
    fn kind_of_arrange_commands() {
        let cases = [
            (
                Command::SelectLayout {
                    window: WindowId(0),
                    choice: LayoutChoice::Next,
                },
                CommandKind::WindowLayout,
            ),
            (
                Command::SwapPane {
                    pane: PaneId(0),
                    with: PaneId(1),
                    focus: true,
                },
                CommandKind::SwapPane,
            ),
            (
                Command::RotateWindow {
                    window: WindowId(0),
                    down: false,
                },
                CommandKind::WindowLayout,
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
            text: String::new().into(),
            overrides: MessageOverrides::default(),
        };
        assert_eq!(message.kind(), CommandKind::DisplayMessage);
        let numbers = Command::DisplayPanes {
            client: ClientId(1),
        };
        assert_eq!(numbers.kind(), CommandKind::DisplayMessage);
        let choose_tree = Command::ChooseTree {
            client: ClientId(1),
            options: crate::command::tree_options(None),
        };
        assert_eq!(choose_tree.kind(), CommandKind::DisplayMessage);
        let reload = Command::SourceFile {
            path: None,
            requester: None,
        };
        assert_eq!(reload.kind(), CommandKind::SourceFile);
    }

    #[test]
    fn every_read_is_server_list() {
        let reads = [
            Command::ListSessions,
            Command::ListWindows {
                scope: WindowScope::All,
            },
            Command::ListPanes {
                scope: PaneScope::Window(WindowId(0)),
                fields: PaneFields::ALL,
            },
            Command::ListPanes {
                scope: PaneScope::Pane(PaneId(0)),
                fields: PaneFields::ALL,
            },
            Command::HasSession {
                session: SessionId(0),
            },
        ];
        for read in reads {
            assert_eq!(read.kind(), CommandKind::ServerList, "{read:?}");
            assert_eq!(read.focus_kinds(), [], "{read:?}");
        }
    }

    #[test]
    fn capture_is_pane_read() {
        let capture = Command::CapturePane {
            pane: PaneId(0),
            range: CaptureRange::default(),
            escapes: false,
        };
        assert_eq!(capture.kind(), CommandKind::CapturePane);
        assert_eq!(capture.focus_kinds(), []);
    }

    #[test]
    fn respawn_is_its_own_kind() {
        let respawn = Command::RespawnPane {
            pane: PaneId(0),
            kill: true,
            command: None,
            cwd: None,
        };
        assert_eq!(respawn.kind(), CommandKind::RespawnPane);
        assert_eq!(respawn.focus_kinds(), []);
        assert_eq!(CommandKind::RespawnPane.to_string(), "pane.respawn");
    }

    #[test]
    fn highlight_is_its_own_kind() {
        let highlight = Command::HighlightPane {
            pane: PaneId(0),
            duration_ms: None,
        };
        assert_eq!(highlight.kind(), CommandKind::HighlightPane);
        assert_eq!(highlight.focus_kinds(), []);
        assert_eq!(CommandKind::HighlightPane.to_string(), "pane.highlight");
        assert!(CommandKind::HighlightPane.allowed_by_default());
    }

    #[test]
    fn setting_an_option_is_its_own_kind() {
        let set = Command::SetOption {
            session: SessionId(0),
            name: "@x".into(),
            value: None,
        };
        assert_eq!(set.kind(), CommandKind::SetOption);
        assert_eq!(set.focus_kinds(), []);
        assert_eq!(CommandKind::SetOption.to_string(), "session.option");
    }

    #[test]
    fn wait_is_pane_read() {
        let until = WaitFor::from_wire(None, None, true, 1_000, None).expect("in bounds");
        let wait = Command::WaitPane {
            pane: PaneId(0),
            until,
        };
        assert_eq!(wait.kind(), CommandKind::CapturePane);
        assert_eq!(wait.focus_kinds(), []);
    }

    #[test]
    fn buffer_commands_are_buffer_kinds_and_paste_is_input() {
        let cases = [
            (
                Command::SetBuffer {
                    name: None,
                    text: "x".into(),
                    append: false,
                    clipboard: None,
                    shown: None,
                    pin: None,
                },
                CommandKind::BufferWrite,
            ),
            (
                Command::RenameBuffer {
                    name: None,
                    new_name: "n".into(),
                    pin: None,
                },
                CommandKind::BufferWrite,
            ),
            (
                Command::DeleteBuffer {
                    name: None,
                    pin: None,
                },
                CommandKind::BufferWrite,
            ),
            (Command::ListBuffers, CommandKind::BufferRead),
            (
                Command::PasteBuffer {
                    pane: PaneId(0),
                    name: None,
                    delete: false,
                    bracket: true,
                    separator: "\r".into(),
                    shown: None,
                    pin: None,
                },
                CommandKind::SendInput,
            ),
            (
                Command::copy(Some(ClientId(1)), "x".into(), false),
                CommandKind::BufferWrite,
            ),
        ];
        for (cmd, kind) in cases {
            assert_eq!(cmd.kind(), kind, "{cmd:?}");
            assert_eq!(cmd.focus_kinds(), [], "{cmd:?}");
        }
    }

    #[test]
    fn copy_is_a_new_automatic_buffer_for_the_clipboard() {
        assert_eq!(
            Command::copy(Some(ClientId(4)), "yank".into(), false),
            Command::SetBuffer {
                name: None,
                text: "yank".into(),
                append: false,
                clipboard: Some(ClientId(4)),
                shown: None,
                pin: None,
            }
        );
    }

    #[test]
    fn the_clipboard_kind_is_only_a_side_check() {
        assert_eq!(
            CommandKind::from_name("client.clipboard"),
            Some(CommandKind::ClientClipboard)
        );
        assert!(CommandKind::ALL.contains(&CommandKind::ClientClipboard));
    }

    fn break_pane(focus: bool) -> Command {
        Command::BreakPane {
            pane: PaneId(0),
            focus,
        }
    }

    fn join(focus: bool) -> Command {
        Command::JoinPane {
            pane: PaneId(0),
            beside: PaneId(1),
            axis: Axis::LeftRight,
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
    fn focus_kinds_only_for_focusing_splits_windows_and_joins() {
        let input = Command::SendInput {
            pane: PaneId(0),
            bytes: Vec::new(),
            typed: true,
        };
        let cases: [(Command, &[CommandKind]); 9] = [
            (split(true), &[CommandKind::SelectPane]),
            (new_window(true), &[CommandKind::SelectWindow]),
            (break_pane(true), &[CommandKind::SelectWindow]),
            (
                join(true),
                &[CommandKind::SelectPane, CommandKind::SelectWindow],
            ),
            (break_pane(false), &[]),
            (join(false), &[]),
            (split(false), &[]),
            (new_window(false), &[]),
            (input, &[]),
        ];
        for (command, expected) in cases {
            assert_eq!(command.focus_kinds(), expected);
        }
    }

    #[test]
    fn allowed_by_default_is_true_for_safe_and_own_panes_kinds_only() {
        for kind in [
            CommandKind::SplitPane,
            CommandKind::ServerList,
            CommandKind::BufferRead,
            CommandKind::RespawnPane,
        ] {
            assert!(kind.allowed_by_default(), "{kind}");
        }
        for kind in [
            CommandKind::SelectPane,
            CommandKind::SendInput,
            CommandKind::SourceFile,
            CommandKind::ClientClipboard,
        ] {
            assert!(!kind.allowed_by_default(), "{kind}");
        }
    }
}
