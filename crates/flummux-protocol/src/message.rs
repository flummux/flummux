//! Messages exchanged over the socket.
//!
//! Postcard encodes enum variants by index, so the order of variants is part
//! of the wire format. The handshake variants are frozen at the front.

use crate::frame::{FrameUpdate, Size};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Messages sent by a client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClientMessage {
    /// Opens the handshake. Variant 0 must never move or change shape.
    Hello {
        /// The client's protocol version.
        version: u32,
    },
    /// Creates a session, optionally attaching to it.
    NewSession {
        /// Session name; the server picks one if absent.
        name: Option<String>,
        /// Command to run instead of the default shell.
        command: Option<Vec<String>>,
        /// Working directory for the command.
        cwd: Option<PathBuf>,
        /// The client's terminal size.
        size: Size,
        /// Whether to attach the sending client.
        attach: bool,
    },
    /// Attaches to an existing session.
    AttachSession {
        /// Session name; the most recent session if absent.
        target: Option<String>,
        /// The client's terminal size.
        size: Size,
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
        /// The pane the command is aimed at (`$FLUMMUX_PANE`); the most
        /// recently used session's active pane if absent.
        pane: Option<u32>,
    },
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
    /// A session was created.
    SessionCreated {
        /// The session's name.
        name: String,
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
    },
    /// Which reporting modes the host terminal should have on. Sent after
    /// attaching, whenever the configuration is reloaded, and whenever
    /// `motion` changes.
    HostModes {
        /// Whether to report mouse events (SGR, button-event tracking;
        /// any-event tracking while `motion`).
        mouse: bool,
        /// Whether to report the terminal gaining and losing focus.
        focus_events: bool,
        /// Whether to report pointer motion with no button held (any-event
        /// tracking, 1003): a pane on show asked for it. Meaningful only with
        /// `mouse`.
        motion: bool,
    },
}

/// Why a client was detached.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DetachReason {
    /// The client asked to detach.
    Requested,
    /// The attached session ended.
    SessionExited,
    /// The server is shutting down.
    ServerExiting,
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let ok = ServerMessage::CommandResult { error: None };
        assert_eq!(postcard::to_stdvec(&ok).unwrap(), [0x07, 0x00]);
        let failed = ServerMessage::CommandResult {
            error: Some("no".into()),
        };
        assert_eq!(
            postcard::to_stdvec(&failed).unwrap(),
            [0x07, 0x01, 0x02, b'n', b'o']
        );
    }

    #[test]
    fn host_modes_encoding_is_frozen() {
        let modes = ServerMessage::HostModes {
            mouse: true,
            focus_events: false,
            motion: true,
        };
        assert_eq!(
            postcard::to_stdvec(&modes).unwrap(),
            [0x08, 0x01, 0x00, 0x01]
        );
    }
}
