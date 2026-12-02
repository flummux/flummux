//! Identifiers and the session model.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

use flummux_protocol::{ServerMessage, Size};
use tokio::sync::mpsc;

use crate::keys::PrefixDecoder;
use crate::layout::Layout;
use crate::pty::PaneHandle;
use crate::render::Grid;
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
    /// Identifies a window for the lifetime of the server.
    WindowId(u32),
    "@"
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
pub(crate) struct Pane {
    /// This pane's id.
    pub(crate) id: PaneId,
    /// The agent that created it, which may type into it in safe mode.
    pub(crate) owner: Option<AgentId>,
    /// The way to talk to the running process.
    pub(crate) handle: PaneHandle,
    /// What the pane currently shows.
    pub(crate) screen: Box<dyn Screen>,
    /// The size its PTY and screen last accepted.
    pub(crate) size: Size,
}

/// A window: panes arranged by a layout, one of them active.
pub(crate) struct Window {
    /// This window's id.
    pub(crate) id: WindowId,
    /// Its position in the session's window list.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "used by new-window and select-window")
    )]
    pub(crate) index: u32,
    /// Where each pane sits.
    pub(crate) layout: Layout,
    /// The panes, by id.
    pub(crate) panes: BTreeMap<PaneId, Pane>,
    /// The pane that has focus.
    pub(crate) active: PaneId,
    /// The pane that had focus before it.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "used by split-window and select-pane")
    )]
    pub(crate) last_active: Option<PaneId>,
    /// Whether the active pane fills the whole window.
    pub(crate) zoomed: bool,
}

impl Window {
    /// A window of one pane, laid out at the pane's size.
    pub(crate) fn new(id: WindowId, index: u32, pane: Pane) -> Window {
        let active = pane.id;
        Window {
            id,
            index,
            layout: Layout::new(active, pane.size),
            panes: BTreeMap::from([(active, pane)]),
            active,
            last_active: None,
            zoomed: false,
        }
    }

    /// The size each pane should be: its rectangle, or the whole window for
    /// a zoomed active pane.
    pub(crate) fn pane_sizes(&self) -> Vec<(PaneId, Size)> {
        let window = self.layout.size();
        self.layout
            .rects()
            .into_iter()
            .map(|(id, rect)| {
                let zoomed = self.zoomed && id == self.active;
                (id, if zoomed { window } else { rect.size() })
            })
            .collect()
    }
}

/// A named session: windows, one of them active.
pub(crate) struct Session {
    /// This session's id.
    pub(crate) id: SessionId,
    /// The name clients attach by.
    pub(crate) name: String,
    /// The windows, by id.
    pub(crate) windows: BTreeMap<WindowId, Window>,
    /// The window clients see.
    pub(crate) active: WindowId,
    /// The window that was active before it.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "used by new-window and select-window")
    )]
    pub(crate) last_window: Option<WindowId>,
    /// The size its windows are laid out at: the smallest attached client.
    pub(crate) size: Size,
    /// Where new panes start.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "used by split-window and new-window")
    )]
    pub(crate) cwd: Option<PathBuf>,
    /// Whether a pane resize could not be queued and must be retried.
    pub(crate) resize_pending: bool,
    /// Whether the screen changed since frames were last sent.
    pub(crate) dirty: bool,
}

impl Session {
    /// The window clients see.
    pub(crate) fn active_window(&self) -> Option<&Window> {
        self.windows.get(&self.active)
    }

    /// The window clients see, for changing.
    #[expect(dead_code, reason = "used by select-pane and zoom-pane")]
    pub(crate) fn active_window_mut(&mut self) -> Option<&mut Window> {
        self.windows.get_mut(&self.active)
    }
}

/// Where a client's keystrokes go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Focus {
    /// The session it is attached to.
    pub(crate) session: SessionId,
    /// That session's active window.
    pub(crate) window: WindowId,
    /// That window's active pane.
    pub(crate) pane: PaneId,
}

/// A connected client as the state sees it.
pub(crate) struct ClientEntry {
    /// Where messages for this client go. Only ever `try_send` to it.
    pub(crate) tx: mpsc::Sender<ServerMessage>,
    /// The client's terminal size.
    pub(crate) size: Size,
    /// The session it shows, if any.
    pub(crate) attached: Option<SessionId>,
    /// Whether its next frame must be a full one rather than a diff.
    pub(crate) needs_full: bool,
    /// The last frame the client was sent, which the next one is diffed
    /// against.
    pub(crate) last_frame: Option<Grid>,
    /// Its prefix key state, kept between reads.
    pub(crate) keys: PrefixDecoder,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pane_id_displays_with_percent_prefix() {
        assert_eq!(PaneId(3).to_string(), "%3");
    }

    #[test]
    fn window_id_displays_with_at_prefix() {
        assert_eq!(WindowId(2).to_string(), "@2");
    }
}
