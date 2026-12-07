//! The tools that type into panes: `send-keys`.

mod send_keys;

use crate::tools::Route;

/// The input tools.
pub(super) fn routes() -> Vec<Route> {
    routes_of![send_keys::SendKeys]
}
