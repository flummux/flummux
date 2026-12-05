//! Terminal front end: paints server frames onto the host terminal and
//! restores the terminal on every exit path.
#![forbid(unsafe_code)]

mod attached;
mod exit_line;
mod fold;
mod paint;
mod signals;
mod terminal;

pub use attached::{AttachOutcome, AttachTarget, ClientError, attach};
pub use exit_line::{report_exit, write_exit_line};
