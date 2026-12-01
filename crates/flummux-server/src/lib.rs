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

mod model;
// Nothing consumes the spawner until the event loop lands, so most of it is
// dead in non-test builds. The expectation fails to compile once it is used.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "first consumed by the event loop task (Task 9)")
)]
mod pty;

pub use model::PaneId;
pub use pty::SpawnError;
