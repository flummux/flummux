//! The tools that type into panes: `send-keys`.

mod send_keys;

use crate::tools::{Route, route};

/// The input tools.
pub(super) fn routes() -> Vec<Route> {
    vec![route::<send_keys::SendKeys>()]
}
