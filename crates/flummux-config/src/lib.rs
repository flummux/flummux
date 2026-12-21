//! Configuration file for flummux: where it lives, how it is read and what
//! shape it has.
//!
//! This crate checks the file's shape and supplies defaults. What the names in
//! it mean (keys, commands, styles) is the server's business.
#![forbid(unsafe_code)]

mod actions;
mod bindings;
mod copy_mode;
mod load;
mod locate;
mod schema;
#[cfg(test)]
mod tests;

pub use bindings::{BindingSpec, MAX_TABLE_NAME, Origin, Table};
pub use load::{ConfigError, load, parse};
pub use locate::{ConfigSource, locate};
pub use schema::{
    Agents, BorderLines, Config, InputMode, ModeKeys, Options, PulseEffect, RemainOnExit,
    RippleDirection, SetClipboard, Status, StatusPosition,
};
pub use schema::{BellAction, DEFAULT_RIPPLE_DEPTH, DEFAULT_RIPPLE_WIDTH, VisualBell, WindowSize};
