//! Messages exchanged over the socket.
//!
//! Postcard encodes enum variants by index, so the order of variants is part
//! of the wire format. The handshake variants are frozen at the front.

use crate::agent::{AgentReply, AgentRequest};
use crate::environment::ClientEnvironment;
use crate::frame::FrameUpdate;
use flummux_types::{HostColors, MouseReport, Size};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// The terminal a client attaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostTerminal {
    /// The size of the terminal.
    pub size: Size,
    /// The terminal's erase character (`VERASE`) as its termios gives it,
    /// which the server reads as the Backspace key. One that is turned off is
    /// the platform's value for that.
    pub erase: u8,
}

/// What a [`ClientMessage::NewSession`] asks for. The default is a new
/// session that runs the default shell under a name the server picks, without
/// attaching to it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewSession {
    /// Session name; the server picks one if absent.
    pub name: Option<String>,
    /// Command to run instead of the default shell.
    pub command: Option<Vec<String>>,
    /// Working directory for the command. The user's home directory stands in
    /// for it when it is `None` or cannot be used.
    pub cwd: Option<PathBuf>,
    /// The terminal of the sending client, to attach it to the session, or
    /// `None` to leave the session detached: a new one then starts at the
    /// server's `default-size`.
    pub attach: Option<HostTerminal>,
    /// Whether a session that is already there is used instead of creating
    /// one: the one called `name`, compared whole, or the one a person created
    /// or attached to last if `name` is absent. `command` and `cwd` are then
    /// ignored.
    pub reuse: bool,
    /// The format of a line that describes the session, if one is wanted.
    pub print: Option<String>,
    /// The variables that the session takes from the sending client when it
    /// is created or, with `attach`, attached to.
    pub environment: ClientEnvironment,
}

/// Messages sent by a client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClientMessage {
    /// Opens the handshake. Variant 0 must never move or change shape.
    Hello {
        /// The client's protocol version.
        version: u32,
    },
    /// Creates a session, or finds one, and optionally attaches to it.
    NewSession(NewSession),
    /// Attaches to an existing session.
    AttachSession {
        /// Session target (`$N`, `NAME` or `=NAME`); the session a person
        /// created or attached to last if absent.
        target: Option<String>,
        /// The terminal to attach.
        terminal: HostTerminal,
        /// The variables that the session takes from the sending client.
        environment: ClientEnvironment,
    },
    /// Raw bytes typed at the client's terminal. The server acts on its own
    /// key bindings and forwards the rest to the attached pane.
    Input(Vec<u8>),
    /// The client's terminal was resized.
    Resize(Size),
    /// Runs one command line (`select-pane -L`, `source-file`) without
    /// attaching. The server answers with exactly one
    /// [`ServerMessage::CommandResult`].
    Command {
        /// The command word and its arguments, as the shell split them.
        args: Vec<String>,
        /// The pane the command is aimed at (`$FLUMMUX_PANE`); if absent, the
        /// active pane of the session a person created or attached to last.
        pane: Option<u32>,
    },
    /// Registers the connection as one agent. Sent once, after the handshake
    /// and before any [`ClientMessage::AgentRequest`].
    AgentHello {
        /// The pane the agent runs in (`$FLUMMUX_PANE`), if any.
        origin_pane: Option<u32>,
        /// The agent host's own label for itself; untrusted. The server logs
        /// it with every character that is not alphanumeric, ASCII punctuation
        /// or a plain space replaced, cut to 32 characters.
        name: Option<String>,
    },
    /// One typed request from an agent.
    AgentRequest {
        /// Chosen by the sender and echoed in the
        /// [`ServerMessage::AgentReply`], so calls may overlap.
        id: u64,
        /// What the agent asks for.
        request: AgentRequest,
    },
    /// What the client's terminal answered when asked for its colours: all the
    /// client knows so far. Sent when it changes, at any time after attaching.
    HostColors(HostColors),
}

/// Messages sent by the server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServerMessage {
    /// The handshake succeeded. Variant 0 must never move.
    Welcome,
    /// The client's version is not supported. Variant 1 must never move.
    VersionMismatch {
        /// The server's protocol version.
        server_version: u32,
    },
    /// The session asked for exists: it was created or, with
    /// [`NewSession::reuse`], found. The client was not attached to it.
    SessionCreated {
        /// The session's name.
        name: String,
        /// What to print: the line [`NewSession::print`] asked for, with its
        /// newline, or nothing.
        output: String,
    },
    /// The client is now attached.
    Attached {
        /// The session's name.
        name: String,
    },
    /// A screen update.
    Frame(FrameUpdate),
    /// The client was detached.
    Detached {
        /// Why.
        reason: DetachReason,
    },
    /// A request failed.
    Error {
        /// Human-readable description.
        message: String,
    },
    /// How a [`ClientMessage::Command`] went.
    CommandResult {
        /// Why it failed, or `None` when it succeeded.
        error: Option<String>,
        /// What the command printed, sent to the command line's stdout as it
        /// is; empty when it prints nothing.
        output: String,
    },
    /// Which reporting modes the host terminal should have on. Sent after
    /// attaching, whenever the configuration is reloaded, and whenever either
    /// value changes.
    HostModes {
        /// How much of the mouse to report, in SGR form.
        mouse: MouseReport,
        /// Whether to report the terminal gaining and losing focus.
        focus_events: bool,
    },
    /// The connection is registered as an agent.
    AgentWelcome {
        /// The id the server gave the agent.
        agent: u64,
    },
    /// How the [`ClientMessage::AgentRequest`] with this `id` went.
    AgentReply {
        /// The id of the request this answers.
        id: u64,
        /// The reply, or why the request failed.
        result: Result<AgentReply, String>,
    },
    /// Write `text` to the host terminal's clipboard. Sent only to attached
    /// clients, and `text` is at most 1 MiB. The client writes the escape
    /// sequence itself: the server never sends one.
    SetClipboard {
        /// The text to put on the clipboard.
        text: String,
    },
    /// The title the client's terminal should show (`set-titles`); sent when
    /// it changes.
    Title {
        /// The title, with no control character.
        title: String,
    },
    /// Ring the host terminal's bell: a pane of the client's session rang its
    /// own, or the person is notified of an agent.
    Bell,
    /// Something the command a command-line client sent warns about, queued
    /// before the `CommandResult` that answers it. The command line writes it
    /// to stderr as `flummux: warning: MESSAGE`.
    Warning {
        /// What the command warns about.
        message: String,
    },
    /// Show a desktop notification through the host terminal. Sent only to
    /// attached clients. The client writes the escape sequence itself: the
    /// server never sends one.
    Notification {
        /// Which escape sequence the terminal understands.
        sequence: NotificationSequence,
        /// The title: one line without control characters.
        title: String,
        /// The text: one line without control characters.
        text: String,
    },
}

/// The escape sequence that shows a desktop notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotificationSequence {
    /// OSC 9, which has no title of its own.
    Osc9,
    /// OSC 99, with the title and the text as two parts.
    Osc99,
    /// OSC 777.
    Osc777,
}

/// Why a client was detached.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DetachReason {
    /// A detach was asked for, by the client or on its behalf.
    Requested {
        /// The session's name when the client left it, which the client
        /// prints.
        session: String,
    },
    /// The attached session ended.
    SessionExited,
    /// The server is shutting down.
    ServerExiting,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SplitAxis;

    #[test]
    fn size_encoding_is_frozen() {
        use crate::{MAX_COLS, MAX_ROWS};
        assert_eq!(
            postcard::to_stdvec(&Size::new(80, 24)).unwrap(),
            [0x50, 0x18]
        );
        assert_eq!(
            postcard::to_stdvec(&Size::new(MAX_COLS, MAX_ROWS)).unwrap(),
            [0x80, 0x04, 0x80, 0x02]
        );
    }

    #[test]
    fn hello_encoding_is_frozen() {
        let bytes = postcard::to_stdvec(&ClientMessage::Hello { version: 1 }).unwrap();
        assert_eq!(bytes, [0x00, 0x01]);
    }

    #[test]
    fn host_colors_encoding_is_frozen() {
        let colors = HostColors {
            fg: Some([1, 2, 3]),
            bg: None,
        };
        let bytes = postcard::to_stdvec(&ClientMessage::HostColors(colors)).unwrap();
        assert_eq!(bytes, [0x08, 0x01, 1, 2, 3, 0x00]);
    }

    /// The terminal of the attaching requests below.
    const TERMINAL: HostTerminal = HostTerminal {
        size: Size { cols: 80, rows: 24 },
        erase: 0x7f,
    };

    #[test]
    fn new_session_encoding_is_frozen() {
        let encoded = |asked| postcard::to_stdvec(&ClientMessage::NewSession(asked)).unwrap();
        let detached = [
            0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ];
        assert_eq!(encoded(NewSession::default()), detached);
        let asked = NewSession {
            name: Some("w".into()),
            attach: Some(TERMINAL),
            ..NewSession::default()
        };
        let plain = [
            0x01, 0x01, 0x01, b'w', 0x00, 0x00, 0x01, 0x50, 0x18, 0x7f, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00,
        ];
        assert_eq!(encoded(asked.clone()), plain);
        let reused = [
            0x01, 0x01, 0x01, b'w', 0x00, 0x00, 0x01, 0x50, 0x18, 0x7f, 0x01, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00,
        ];
        assert_eq!(
            encoded(NewSession {
                reuse: true,
                ..asked.clone()
            }),
            reused
        );
        let printed = [
            0x01, 0x01, 0x01, b'w', 0x00, 0x00, 0x01, 0x50, 0x18, 0x7f, 0x00, 0x01, 0x01, b'a',
            0x00, 0x00, 0x00, 0x00, 0x00,
        ];
        assert_eq!(
            encoded(NewSession {
                print: Some("a".into()),
                ..asked
            }),
            printed
        );
    }

    #[test]
    fn attach_session_encoding_is_frozen() {
        let attach = ClientMessage::AttachSession {
            target: None,
            terminal: TERMINAL,
            environment: ClientEnvironment::default(),
        };
        let expected = [0x02, 0x00, 0x50, 0x18, 0x7f, 0x00, 0x00, 0x00, 0x00, 0x00];
        assert_eq!(postcard::to_stdvec(&attach).unwrap(), expected);
    }

    #[test]
    fn session_created_encoding_is_frozen() {
        let created = ServerMessage::SessionCreated {
            name: "w".into(),
            output: "a\n".into(),
        };
        let expected = [0x02, 0x01, b'w', 0x02, b'a', b'\n'];
        assert_eq!(postcard::to_stdvec(&created).unwrap(), expected);
    }

    #[test]
    fn welcome_and_mismatch_encodings_are_frozen() {
        assert_eq!(
            postcard::to_stdvec(&ServerMessage::Welcome).unwrap(),
            [0x00]
        );
        assert_eq!(
            postcard::to_stdvec(&ServerMessage::VersionMismatch { server_version: 7 }).unwrap(),
            [0x01, 0x07]
        );
    }

    #[test]
    fn detached_encodings_are_frozen() {
        let encoded = |reason| postcard::to_stdvec(&ServerMessage::Detached { reason }).unwrap();
        let requested = DetachReason::Requested {
            session: "ab".into(),
        };
        assert_eq!(encoded(requested), [0x05, 0x00, 0x02, b'a', b'b']);
        assert_eq!(encoded(DetachReason::SessionExited), [0x05, 0x01]);
        assert_eq!(encoded(DetachReason::ServerExiting), [0x05, 0x02]);
    }

    #[test]
    fn command_encodings_are_frozen() {
        let command = ClientMessage::Command {
            args: vec!["select-pane".into(), "-L".into()],
            pane: Some(3),
        };
        let mut expected = vec![0x05, 0x02, 0x0b];
        expected.extend_from_slice(b"select-pane");
        expected.extend_from_slice(&[0x02, b'-', b'L', 0x01, 0x03]);
        assert_eq!(postcard::to_stdvec(&command).unwrap(), expected);
        let none = ClientMessage::Command {
            args: Vec::new(),
            pane: None,
        };
        assert_eq!(postcard::to_stdvec(&none).unwrap(), [0x05, 0x00, 0x00]);
    }

    #[test]
    fn command_result_encodings_are_frozen() {
        let ok = ServerMessage::CommandResult {
            error: None,
            output: String::new(),
        };
        assert_eq!(postcard::to_stdvec(&ok).unwrap(), [0x07, 0x00, 0x00]);
        let failed = ServerMessage::CommandResult {
            error: Some("no".into()),
            output: String::new(),
        };
        assert_eq!(
            postcard::to_stdvec(&failed).unwrap(),
            [0x07, 0x01, 0x02, b'n', b'o', 0x00]
        );
        let printed = ServerMessage::CommandResult {
            error: None,
            output: "hi\n".into(),
        };
        assert_eq!(
            postcard::to_stdvec(&printed).unwrap(),
            [0x07, 0x00, 0x03, b'h', b'i', b'\n']
        );
    }

    #[test]
    fn host_modes_encoding_is_frozen() {
        let encoded = |mouse, focus_events| {
            let modes = ServerMessage::HostModes {
                mouse,
                focus_events,
            };
            postcard::to_stdvec(&modes).unwrap()
        };
        for (mouse, level) in [
            (MouseReport::Off, 0x00),
            (MouseReport::Click, 0x01),
            (MouseReport::Drag, 0x02),
            (MouseReport::Motion, 0x03),
        ] {
            assert_eq!(encoded(mouse, false), [0x08, level, 0x00]);
        }
        assert_eq!(encoded(MouseReport::Off, true), [0x08, 0x00, 0x01]);
    }

    #[test]
    fn agent_hello_encodings_are_frozen() {
        let hello = ClientMessage::AgentHello {
            origin_pane: Some(3),
            name: Some("cc".into()),
        };
        assert_eq!(
            postcard::to_stdvec(&hello).unwrap(),
            [0x06, 0x01, 0x03, 0x01, 0x02, b'c', b'c']
        );
        let bare = ClientMessage::AgentHello {
            origin_pane: None,
            name: None,
        };
        assert_eq!(postcard::to_stdvec(&bare).unwrap(), [0x06, 0x00, 0x00]);
    }

    #[test]
    fn agent_request_encodings_are_frozen() {
        // id 300 is a two-byte varint (0xac 0x02); the request's own tag follows.
        let full = ClientMessage::AgentRequest {
            id: 300,
            request: AgentRequest::SplitPane {
                pane: Some(2),
                axis: SplitAxis::TopBottom,
                command: Some(vec!["sh".into()]),
                cwd: Some("/tmp".into()),
                focus: true,
            },
        };
        let mut expected = vec![0x07, 0xac, 0x02, 0x00, 0x01, 0x02, 0x01, 0x01, 0x01, 0x02];
        expected.extend_from_slice(b"sh");
        expected.extend_from_slice(&[0x01, 0x04]);
        expected.extend_from_slice(b"/tmp");
        expected.push(0x01);
        assert_eq!(postcard::to_stdvec(&full).unwrap(), expected);
        let bare = ClientMessage::AgentRequest {
            id: 1,
            request: AgentRequest::SplitPane {
                pane: None,
                axis: SplitAxis::LeftRight,
                command: None,
                cwd: None,
                focus: false,
            },
        };
        assert_eq!(
            postcard::to_stdvec(&bare).unwrap(),
            [0x07, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]
        );
    }

    #[test]
    fn agent_welcome_encoding_is_frozen() {
        let welcome = ServerMessage::AgentWelcome { agent: 7 };
        assert_eq!(postcard::to_stdvec(&welcome).unwrap(), [0x09, 0x07]);
    }

    #[test]
    fn title_encoding_is_frozen() {
        let title = ServerMessage::Title { title: "hi".into() };
        assert_eq!(
            postcard::to_stdvec(&title).unwrap(),
            [0x0c, 0x02, b'h', b'i']
        );
    }

    #[test]
    fn bell_encoding_is_frozen() {
        assert_eq!(postcard::to_stdvec(&ServerMessage::Bell).unwrap(), [0x0d]);
    }

    #[test]
    fn warning_encoding_is_frozen() {
        let warning = ServerMessage::Warning {
            message: "hi".into(),
        };
        assert_eq!(
            postcard::to_stdvec(&warning).unwrap(),
            [0x0e, 0x02, b'h', b'i']
        );
    }

    #[test]
    fn notification_encodings_are_frozen() {
        for (sequence, tag) in [
            (NotificationSequence::Osc9, 0),
            (NotificationSequence::Osc99, 1),
            (NotificationSequence::Osc777, 2),
        ] {
            let notification = ServerMessage::Notification {
                sequence,
                title: "t".into(),
                text: "hi".into(),
            };
            assert_eq!(
                postcard::to_stdvec(&notification).unwrap(),
                [0x0f, tag, 0x01, b't', 0x02, b'h', b'i']
            );
        }
    }

    #[test]
    fn agent_reply_encodings_are_frozen() {
        let created = ServerMessage::AgentReply {
            id: 1,
            result: Ok(AgentReply::PaneCreated { pane: 4 }),
        };
        assert_eq!(
            postcard::to_stdvec(&created).unwrap(),
            [0x0a, 0x01, 0x00, 0x00, 0x04]
        );
        let failed = ServerMessage::AgentReply {
            id: 2,
            result: Err("no".into()),
        };
        assert_eq!(
            postcard::to_stdvec(&failed).unwrap(),
            [0x0a, 0x02, 0x01, 0x02, b'n', b'o']
        );
    }

    #[test]
    fn set_clipboard_encoding_is_frozen() {
        let clipboard = ServerMessage::SetClipboard { text: "hi".into() };
        assert_eq!(
            postcard::to_stdvec(&clipboard).unwrap(),
            [0x0b, 0x02, b'h', b'i']
        );
    }
}
