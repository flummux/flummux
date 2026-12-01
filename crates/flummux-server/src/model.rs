//! Identifiers and the session model.

use std::fmt;

/// Identifies a pane for the lifetime of the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PaneId(pub(crate) u32);

impl fmt::Display for PaneId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "%{}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pane_id_displays_with_percent_prefix() {
        assert_eq!(PaneId(3).to_string(), "%3");
    }
}
