//! The terminal emulator behind flummux panes.
//!
//! [`Terminal`] parses the bytes a program writes to its pseudoterminal and
//! keeps the screen they draw: a grid of [`flummux_types::Cell`]s, a
//! [`flummux_types::Cursor`] and the [`Modes`] the program asked for. It
//! owns the meaning of every sequence it understands; `vte` only splits the
//! byte stream into them.
#![forbid(unsafe_code)]

mod alt;
mod cell;
mod charset;
mod clipboard;
mod cursor;
mod edit;
pub mod fuzz;
mod grid;
mod join;
mod modes;
mod notification;
mod perform;
mod print;
mod reflow;
mod rename;
mod reply;
mod scrollback;
mod sgr;
mod sync;
mod terminal;
#[cfg(test)]
mod testing;
mod title;
mod utf8;
mod width;

pub use scrollback::Scrollback;
pub use terminal::{Config, Fed, Modes, Size, Terminal};
pub use title::MAX_TITLE_BYTES;
pub use width::{char_width, joined_width};
