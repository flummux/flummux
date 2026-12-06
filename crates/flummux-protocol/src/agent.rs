//! Typed requests an agent sends through its bridge, and the replies it gets.
//!
//! Postcard encodes enum variants by index, so the order of variants is part
//! of the wire format: variants are only ever appended.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// One request from an agent, carried by
/// [`ClientMessage::AgentRequest`](crate::ClientMessage::AgentRequest).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentRequest {
    /// Splits a pane in two, starting a command in the new pane.
    SplitPane {
        /// The pane to split; `None` means the agent's origin pane (the pane
        /// named in its [`ClientMessage::AgentHello`](crate::ClientMessage::AgentHello)).
        pane: Option<u32>,
        /// How the two panes are arranged.
        axis: SplitAxis,
        /// Program and arguments; the default command when `None`.
        command: Option<Vec<String>>,
        /// Working directory; the session's when `None`.
        cwd: Option<PathBuf>,
        /// Whether the new pane becomes the window's active pane.
        focus: bool,
    },
}

/// How the two panes of a split are arranged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SplitAxis {
    /// Side by side (tmux `split-window -h`).
    LeftRight,
    /// One above the other (tmux `split-window -v`).
    TopBottom,
}

/// What a successful [`AgentRequest`] produced, carried by
/// [`ServerMessage::AgentReply`](crate::ServerMessage::AgentReply).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentReply {
    /// An [`AgentRequest::SplitPane`] created a pane.
    PaneCreated {
        /// The new pane's id.
        pane: u32,
    },
}
