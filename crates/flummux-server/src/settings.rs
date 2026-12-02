//! Errors in the configuration the server was given.

/// Why a setting cannot be used, and where in the configuration it was set.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{at}: {message}")]
pub struct SettingsError {
    /// The setting, as the user would find it in the file.
    pub at: String,
    /// What is wrong with it.
    pub message: String,
}
