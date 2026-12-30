//! Terminal front end: paints server frames onto the host terminal and
//! restores the terminal on every exit path.
#![forbid(unsafe_code)]

mod attached;
mod clipboard;
mod fold;
mod frame_painter;
mod host_colors;
mod notification;
mod paint;
mod renderer;
mod signals;
mod terminal;

pub use attached::{AttachOutcome, AttachTarget, ClientError, attach};
pub use frame_painter::FramePainter;
pub use terminal::require_terminal;
