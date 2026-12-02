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
}
