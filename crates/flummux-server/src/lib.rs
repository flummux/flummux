//! The flummux server.
#![forbid(unsafe_code)]

mod command;
// `run_state` is first started by `serve()` in Task 10, so until then the
// loop is dead in non-test builds. An expected item still counts as used for
// what it reaches, so this one expectation keeps the state, renderer and key
// decoder live. Remove it once `serve()` starts the loop.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "run_state is first started by serve() in Task 10")
)]
mod event_loop;
mod keys;
mod model;
mod policy;
// Nothing creates a `PtySpawner` until `serve()` does, so the real PTY side of
// this module is dead in non-test builds. Remove this once `serve()` uses it.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "PtySpawner is first created by serve() in Task 10"
    )
)]
mod pty;
mod render;
mod screen;
mod state;

#[cfg(test)]
mod testing;

pub use command::{Actor, Command, CommandError, CommandKind, Outcome};
pub use model::{AgentId, ClientId, PaneId, SessionId};
pub use policy::{Denied, InputPolicy, Policy};
pub use pty::SpawnError;
