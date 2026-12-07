//! The rows a listing returns: data, not text. Only the command line turns
//! them into text, through the format engine.

use flummux_protocol::Size;

use crate::model::{PaneId, SessionId, WindowId};

/// One session, as a listing describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRow {
    /// The session's id.
    pub id: SessionId,
    /// The session's name.
    pub name: String,
    /// How many windows the session has.
    pub windows: usize,
    /// How many clients are attached to the session.
    pub attached: usize,
}

/// One window, as a listing describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowRow {
    /// The session the window belongs to.
    pub session: SessionRow,
    /// The window's id.
    pub id: WindowId,
    /// The window's index in its session.
    pub index: u32,
    /// The window's name.
    pub name: String,
    /// Whether the window is its session's active window.
    pub active: bool,
    /// Whether the window is its session's last window.
    pub last: bool,
    /// Whether one pane of the window is zoomed.
    pub zoomed: bool,
    /// How many panes the window has.
    pub panes: usize,
    /// The window's layout size.
    pub size: Size,
}

/// One pane, as a listing describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneRow {
    /// The window the pane belongs to.
    pub window: WindowRow,
    /// The pane's id.
    pub id: PaneId,
    /// The pane's position in the window's layout order, from 0.
    pub index: usize,
    /// Whether the pane is its window's active pane.
    pub active: bool,
    /// The size the pane's program and screen last accepted.
    pub size: Size,
    /// The name of the pane's foreground process, when it is known.
    pub command: Option<String>,
    /// The pane's process id, once it has started.
    pub pid: Option<u32>,
    /// How many lines of history `capture-pane -S` can reach.
    pub history: usize,
}
