//! End-to-end tests: the built binary runs under a real PTY or as an agent
//! host's MCP server, auto-starts a real server and drives real `/bin/sh`
//! panes.
#![cfg(test)]

mod cli;
mod crash;
mod cursor;
mod directories;
mod environment;
mod handshake;
mod harness;
mod help;
#[cfg(feature = "mcp")]
mod mcp;
mod messages;
mod queries;
mod script;
mod sessions;
mod start;
mod warnings;
#[cfg(not(feature = "mcp"))]
mod without_mcp;
mod without_terminal;
