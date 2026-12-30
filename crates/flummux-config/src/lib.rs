//! Configuration file for flummux: how it is read and what shape it has.
//!
//! This crate checks the file's shape and supplies defaults. Where the file
//! may be is the caller's choice, and what the names in it mean (keys,
//! commands, styles) is the server's business.
#![forbid(unsafe_code)]

mod actions;
mod bindings;
mod copy_mode;
mod load;
mod schema;
mod source;
#[cfg(test)]
mod tests;

pub use bindings::{
    BindingSpec, COPY_MODE_TABLE, COPY_MODE_VI_TABLE, MAX_TABLE_NAME, Origin, Table,
};
pub use load::{ConfigError, ConfigFile, FileError, load, parse};
pub use schema::{
    Agents, BorderLines, BoxPosition, CommandLineAccess, Config, InputMode, MessageOptions,
    MessageType, ModeKeys, Options, PromptOptions, PulseEffect, RemainOnExit, RippleDirection,
    SetClipboard, Status, StatusPosition,
};
pub use schema::{
    BellAction, NotificationOptions, NotificationTerminal, NotificationWhen, VisualBell, WindowSize,
};
pub use source::ConfigSource;
