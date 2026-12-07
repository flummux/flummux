//! End-to-end tests: the built binary runs under a real PTY or as an agent
//! host's MCP server, auto-starts a real server and drives real `/bin/sh`
//! panes.
#![cfg(test)]

mod cli;
mod harness;
mod mcp;
mod script;
mod sessions;
