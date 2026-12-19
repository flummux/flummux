//! The binding for `set-option`, with the session it names not yet resolved.

use super::SessionRef;
use crate::command::Command;
use crate::model::SessionId;

/// What `set-option` asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SetOptionBinding {
    /// The session whose option it is (`-t`); the current session when
    /// `None`.
    pub(crate) target: Option<SessionRef>,
    /// The option's name: a user option's with its `@`, or
    /// `destroy-unattached`.
    pub(crate) name: String,
    /// The value to set; `None` unsets the option (`-u`).
    pub(crate) value: Option<String>,
}

impl SetOptionBinding {
    /// The command that sets the option of `session` as the binding asks.
    pub(crate) fn command(&self, session: SessionId) -> Command {
        Command::SetOption {
            session,
            name: self.name.clone(),
            value: self.value.clone(),
        }
    }
}
