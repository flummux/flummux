//! The types that flummux's crates share: what a screen is made of and how
//! panes are arranged.
//!
//! `flummux-protocol` re-exports them, so a crate that speaks the protocol
//! names them through it. Many are sent over the socket, where postcard
//! encodes fields in order and enum variants by index: the order of their
//! variants and fields is wire format, and changing it means bumping the
//! protocol's `PROTOCOL_VERSION`.
#![forbid(unsafe_code)]

mod arrange;
mod cursor_style;
pub mod fuzz;
mod screen;

pub use arrange::{PaneDirection, PresetLayout, SplitAxis};
pub use cursor_style::{CursorShape, CursorStyle};
pub use screen::{
    Attrs, Cell, CellWidth, Color, Cursor, HostColors, MAX_COLS, MAX_ROWS, MAX_ZEROWIDTH, Marks,
    MouseReport, Size, Style,
};
