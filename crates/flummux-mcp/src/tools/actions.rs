//! The tools that change the multiplexer.

pub(super) mod split_window;

use crate::tools::{Route, route};

/// The action tools.
pub(super) fn routes() -> Vec<Route> {
    vec![route::<split_window::SplitWindow>()]
}
