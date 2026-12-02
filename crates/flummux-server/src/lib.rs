//! The flummux server.
#![forbid(unsafe_code)]

mod command;
mod event_loop;
mod keys;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used by the compose and state tasks")
)]
mod layout;
mod listener;
mod model;
mod policy;
mod pty;
mod render;
mod screen;
mod state;

#[cfg(test)]
mod testing;

pub use command::{Actor, Axis, Command, CommandError, CommandKind, Direction, Outcome};
pub use listener::{ServeError, ServeOptions, ServeOutcome, serve};
pub use model::{AgentId, ClientId, PaneId, SessionId};
pub use policy::{Denied, InputPolicy, Policy};
pub use pty::SpawnError;
