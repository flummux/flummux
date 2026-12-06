//! The MCP bridge behind `flummux mcp`.
//!
//! [`serve`] speaks MCP to an agent host and the flummux protocol to the
//! server. Each MCP tool call becomes one typed agent request; the bridge
//! registers the connection as an agent before the first one, allots the
//! request ids and hands each reply to the call that waits for it.
#![forbid(unsafe_code)]

mod bridge;
mod error;
mod link;
mod tools;

pub use bridge::{Options, serve};
pub use error::BridgeError;
