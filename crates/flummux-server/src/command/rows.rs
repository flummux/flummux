//! The rows a listing returns: data, not text. Only the command line turns
//! them into text, through the format engine.

use flummux_protocol::Size;

use crate::format::{Format, Variable};
use crate::model::{AgentId, AgentState, PaneExit, PaneId, SessionId, WindowId};

/// The fields of a [`PaneRow`] that cost system calls for each pane, which a
/// pane listing fills in only when asked. Every other field is read from
/// the state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaneFields {
    /// Whether to read the name of each pane's command into
    /// [`PaneRow::command`].
    pub current_command: bool,
    /// Whether to read the directory each pane is in into [`PaneRow::path`].
    pub current_path: bool,
}

impl PaneFields {
    /// Every field.
    pub const ALL: PaneFields = PaneFields {
        current_command: true,
        current_path: true,
    };

    /// The command's name alone.
    pub const CURRENT_COMMAND: PaneFields = PaneFields {
        current_command: true,
        current_path: false,
    };

    /// No costly field.
    pub const NONE: PaneFields = PaneFields {
        current_command: false,
        current_path: false,
    };

    /// The fields `format` may write, an `E:` counting as every one. `None`
    /// stands for a listing's default line, which writes none of them.
    pub(crate) fn written_by(format: Option<&Format>) -> PaneFields {
        let uses = |variable| format.is_some_and(|format| format.uses(variable));
        PaneFields {
            current_command: uses(Variable::PaneCurrentCommand),
            current_path: uses(Variable::PaneCurrentPath),
        }
    }
}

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
    /// When the session was last used, in whole seconds since the Unix
    /// epoch: when a client last attached or moved to it, or sent input while
    /// attached to it, else when it was created.
    pub activity: u64,
}

/// One window, as a listing describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is a separate fact a format variable reads on its own"
)]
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
    /// Whether the window is flagged for a highlight not yet seen: for the
    /// session's active window, only that of a pane behind its zoomed one.
    pub highlighted: bool,
    /// How many panes the window has.
    pub panes: usize,
    /// The window's layout size.
    pub size: Size,
    /// The most urgent state of the agents in the window's panes; `None` when
    /// no pane has one.
    pub agent_state: Option<AgentState>,
}

/// The agent that runs in a pane, as a listing describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentRow {
    /// Its label, made from the name its MCP client gave and empty if that
    /// gave none; with several agents in the pane, that of the one connected
    /// longest.
    pub label: String,
    /// The state shown of it.
    pub state: AgentState,
    /// When that state began, in whole seconds since the Unix epoch.
    pub since: u64,
}

/// One pane, as a listing describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneRow {
    /// The window the pane belongs to.
    pub window: WindowRow,
    /// The pane's id.
    pub id: PaneId,
    /// The pane's number: its position in the window's layout order, counted
    /// from `pane-base-index`.
    pub index: u32,
    /// Whether the pane is its window's active pane.
    pub active: bool,
    /// The size the pane's program and screen last accepted.
    pub size: Size,
    /// The name of the pane's foreground process or, when that cannot be read,
    /// of the process the pane started, when it is known and the listing asked
    /// for it ([`PaneFields::current_command`]).
    pub command: Option<String>,
    /// The directory the pane is in, when it can be read and the listing asked
    /// for it ([`PaneFields::current_path`]).
    pub path: Option<String>,
    /// The pane's process id, once it has started.
    pub pid: Option<u32>,
    /// How many lines of history `capture-pane -S` can reach.
    pub history: usize,
    /// The title the pane's program last set, empty until it sets one.
    pub title: String,
    /// The agent that created the pane; `None` for a person's pane.
    pub owner: Option<AgentId>,
    /// The agent that runs in the pane, unlike [`PaneRow::owner`], which
    /// created it; `None` when none does.
    pub agent: Option<AgentRow>,
    /// How the pane's process ended, once it has and `remain-on-exit` kept
    /// the pane; `None` while it runs or starts.
    pub exit: Option<PaneExit>,
}

/// A row of something in a session.
pub(crate) trait InSession {
    /// The session the row is, or belongs to.
    fn session_id(&self) -> SessionId;
}

impl InSession for SessionRow {
    fn session_id(&self) -> SessionId {
        self.id
    }
}

impl InSession for WindowRow {
    fn session_id(&self) -> SessionId {
        self.session.id
    }
}

impl InSession for PaneRow {
    fn session_id(&self) -> SessionId {
        self.window.session.id
    }
}

/// One paste buffer, as a listing describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BufferRow {
    /// The buffer's name.
    pub name: String,
    /// How many bytes of text it holds.
    pub bytes: usize,
    /// Whether the server named it, so that `buffer-limit` counts it.
    pub automatic: bool,
    /// The agent that holds it as its writer, or `None` when none does, as
    /// when a person or a pane's program wrote it.
    pub writer: Option<AgentId>,
    /// Its first 50 characters, as they are.
    pub sample: String,
}

/// One thing an agent did, as a listing describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivityRow {
    /// When it last happened, in whole seconds since the Unix epoch.
    pub time: u64,
    /// Who did it, what it was, how it went and how many times in a row.
    pub text: String,
}

/// The line that says how many entries of what agents did were `dropped`;
/// `None` when none was.
pub(crate) fn dropped_line(dropped: u64) -> Option<String> {
    (dropped > 0).then(|| format!("older entries dropped: {dropped} (all agents)"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_about_dropped_entries_is_there_only_when_some_were() {
        assert_eq!(dropped_line(0), None);
        let said = "older entries dropped: 301 (all agents)";
        assert_eq!(dropped_line(301).as_deref(), Some(said));
    }
}
