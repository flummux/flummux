//! The options a session holds of its own, over those of the configuration.

use std::collections::BTreeMap;

/// One session's own options. They belong to the session, not to the
/// configuration, and go when it does.
#[derive(Debug, Default)]
pub(crate) struct SessionOptions {
    /// The values of its user options, by name without the `@`.
    user: BTreeMap<String, String>,
}

impl SessionOptions {
    /// The values of its user options, by name without the `@`.
    pub(crate) fn user(&self) -> &BTreeMap<String, String> {
        &self.user
    }
}
