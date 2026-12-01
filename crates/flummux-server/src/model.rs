//! Identifiers and the session model.

use std::fmt;

use flummux_protocol::{ServerMessage, Size};
use tokio::sync::mpsc;

use crate::pty::PaneHandle;
use crate::screen::Screen;

/// Declares an id newtype that displays as `prefix` followed by the number.
macro_rules! id_type {
    ($(#[$meta:meta])* $name:ident($inner:ty), $prefix:literal) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub(crate) $inner);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, concat!($prefix, "{}"), self.0)
            }
        }
    };
}

id_type!(
    /// Identifies a pane for the lifetime of the server.
    PaneId(u32),
    "%"
);
id_type!(
    /// Identifies a session for the lifetime of the server.
    SessionId(u32),
    "$"
);
id_type!(
    /// Identifies a connected client (a human's terminal).
    ClientId(u64),
    "client "
);
id_type!(
    /// Identifies an agent (an MCP connection).
    AgentId(u64),
    "agent "
);

/// A pane: a process on a PTY and the screen its output builds.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "built by State, which the event loop first creates in Task 9"
    )
)]
pub(crate) struct Pane {
    /// This pane's id.
    pub(crate) id: PaneId,
    /// The agent that created it, which may type into it in safe mode.
    pub(crate) owner: Option<AgentId>,
    /// The way to talk to the running process.
    pub(crate) handle: PaneHandle,
    /// What the pane currently shows.
    pub(crate) screen: Box<dyn Screen>,
}

/// A named session. Milestone 1 has exactly one pane per session.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "built by State, which the event loop first creates in Task 9"
    )
)]
pub(crate) struct Session {
    /// This session's id.
    pub(crate) id: SessionId,
    /// The name clients attach by.
    pub(crate) name: String,
    /// The session's only pane.
    pub(crate) pane: Pane,
    /// The size the pane is laid out at.
    pub(crate) size: Size,
}

/// A connected client as the state sees it.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "built by State, which the event loop first creates in Task 9"
    )
)]
pub(crate) struct ClientEntry {
    /// Where messages for this client go. Only ever `try_send` to it.
    pub(crate) tx: mpsc::Sender<ServerMessage>,
    /// The client's terminal size.
    pub(crate) size: Size,
    /// The session it shows, if any.
    pub(crate) attached: Option<SessionId>,
    /// Whether its next frame must be a full one rather than a diff.
    pub(crate) needs_full: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pane_id_displays_with_percent_prefix() {
        assert_eq!(PaneId(3).to_string(), "%3");
    }
}
