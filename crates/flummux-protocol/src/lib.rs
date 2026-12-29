//! Wire protocol between the flummux server and its front ends.
//!
//! Messages are postcard-encoded and length-prefixed. The first message in
//! each direction is the version handshake, whose encoding is frozen so that
//! mismatched peers can always reject each other cleanly.
#![forbid(unsafe_code)]

mod agent;
mod codec;
mod cursor_style;
mod excerpt;
mod frame;
pub mod fuzz;
mod handshake;
mod message;
mod socket;

pub use agent::{
    AgentReply, AgentRequest, BufferInfo, DEFAULT_HIGHLIGHT_MS, DEFAULT_WAIT_TIMEOUT_MS,
    HIGHLIGHT_MS_RANGE, KeyInput, LayoutStep, MAX_MESSAGE_MS, MAX_PROMPT_ID, MAX_PROMPT_OPTIONS,
    MAX_WAIT_PATTERN, MAX_WAIT_TEXT, MessageKind, MessagePosition, PROMPT_MS_RANGE, PaneDirection,
    PaneInfo, PaneStep, PanesOf, PresetLayout, PromptEnd, PromptOption, ReportedState, SessionInfo,
    SplitAxis, SwapWith, WAIT_MS_RANGE, WaitEnd, WindowInfo, WindowsOf,
};
pub use codec::{CodecError, encode_message, read_message, write_message};
pub use cursor_style::{CursorShape, CursorStyle};
pub use excerpt::excerpt;
pub use frame::{
    Attrs, Cell, CellRun, CellWidth, Color, Cursor, FrameUpdate, MAX_COLS, MAX_ROWS, MAX_ZEROWIDTH,
    Marks, Size, Style, TermModes,
};
pub use handshake::{HandshakeError, client_handshake, server_handshake};
pub use message::{
    ClientMessage, DetachReason, HostTerminal, MouseReport, NewSession, ServerMessage,
};
pub use socket::{
    DEFAULT_SOCKET_NAME, SERVER_VAR, SocketError, SocketPaths, ensure_private_dir, from_env,
    resolve, server_var, socket_from_var,
};

/// Version of the wire protocol. Bump on any incompatible change.
pub const PROTOCOL_VERSION: u32 = 27;

/// Largest accepted message body in bytes; guards against hostile lengths.
pub const MAX_MESSAGE_LEN: u32 = 16 * 1024 * 1024;
