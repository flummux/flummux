//! The flummux server.
#![forbid(unsafe_code)]

mod bindings;
mod buffers;
mod clock;
mod command;
mod copy;
mod event_loop;
mod floating;
mod format;
pub mod fuzz;
mod host;
mod job;
mod keys;
mod layout;
mod listener;
mod local_time;
mod lone_pane;
mod model;
mod outbox;
mod peer;
mod plain;
mod policy;
mod pty;
mod recent;
mod render;
mod same_variants;
mod screen;
mod session_options;
mod settings;
mod start_dir;
mod state;

#[cfg(test)]
mod testing;

pub use bindings::{
    CommandGroup, CommandHelp, HelpText, TargetError, asks_for_help, command_help, command_helps,
};
pub use buffers::BufferError;
pub use command::BufferPin;
pub use command::{
    ActivityRow, Actor, AgentRow, Ask, Axis, BufferRow, CaptureRange, Choice, Command,
    CommandError, CommandKind, CommandTarget, Direction, DisplayText, ExitWatch, LayoutChoice,
    LineBound, MessageOverrides, Outcome, PaneFields, PaneRow, PaneScope, PaneTarget, Preset,
    QuestionText, Requester, SessionRow, TreeOptions, WaitFor, WaitPattern, WindowRow, WindowScope,
    WindowTarget,
};
pub use copy::{AfterCopy, CopyAction, CopySource, CopyWhat, Motion as CopyMotion, RectChange};
pub use copy::{CopySearch, SearchDirection, SearchText};
pub use format::{Environment, ExpandError};
pub use listener::{ServeError, ServeOptions, ServeOutcome, serve};
pub use lone_pane::LonePane;
pub use model::{AgentId, AgentState, ClientId, PaneExit, PaneId, SessionId, WindowId};
pub use policy::Denied;
pub use pty::SpawnError;
pub use session_options::OptionError;
pub use settings::{ConfigLoader, LoadError, LoadedConfig, ServerConfig, SettingsError};
pub use start_dir::StartDir;
