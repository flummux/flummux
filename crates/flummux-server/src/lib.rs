//! The flummux server.
#![forbid(unsafe_code)]

// Nothing outside this module consumes `Screen` until the pane task lands, so
// the whole module is dead in non-test builds. The expectation fails to
// compile once it is used, which forces its removal.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "Screen is first consumed by the pane task")
)]
mod screen;

mod command;
mod model;
mod policy;
// Nothing consumes the spawner until the event loop lands, so most of it is
// dead in non-test builds. The expectation fails to compile once it is used.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "first consumed by the event loop task (Task 9)")
)]
mod pty;

// Nothing consumes the renderer until the event loop lands, so it is dead in
// non-test builds. The expectation fails to compile once it is used.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "first consumed by the event loop task (Task 9)")
)]
mod render;

// Nothing builds a `State` until the event loop lands, so it and everything it
// alone uses is dead in non-test builds.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "first consumed by the event loop task (Task 9)")
)]
mod state;

pub use command::{Actor, Command, CommandError, CommandKind, Outcome};
pub use model::{AgentId, ClientId, PaneId, SessionId};
pub use policy::{Denied, InputPolicy, Policy};
pub use pty::SpawnError;
