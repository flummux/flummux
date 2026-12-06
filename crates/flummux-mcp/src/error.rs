//! Why the bridge stopped.

use flummux_protocol::CodecError;

/// Why [`serve`](crate::serve) stopped other than by the MCP side closing.
#[derive(Debug, thiserror::Error)]
pub enum BridgeError {
    /// The server closed its end of the stream.
    #[error("the flummux server went away")]
    ServerClosed,
    /// Reading from or writing to the server failed.
    #[error("the flummux server went away")]
    ServerFailed(#[source] CodecError),
    /// The server refused to register this connection as an agent.
    #[error("the flummux server refused this agent: {0}")]
    Refused(String),
    /// The MCP client's initialisation failed.
    #[error("MCP initialisation failed")]
    Initialize(#[source] Box<dyn std::error::Error + Send + Sync>),
    /// The task serving MCP stopped without finishing.
    #[error("the MCP service stopped unexpectedly")]
    Service(#[source] tokio::task::JoinError),
}
