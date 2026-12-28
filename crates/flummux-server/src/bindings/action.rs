//! What a binding does once it is aimed.

use crate::command::{Command, CommandError};
use crate::floating::{Renaming, Searching};

/// What a binding does, once it is aimed at where a client is looking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BindingAction {
    /// Runs a command.
    Run(Command),
    /// Asks the person for a new name, which only a key can do.
    Prompt(Renaming),
    /// Asks the person for the text of a search, which only a key can do.
    Search(Searching),
    /// Does nothing: there is nothing to run.
    Nothing,
}

impl BindingAction {
    /// The command to run where nobody can be asked for an argument, or
    /// `None` when there is nothing to do.
    ///
    /// # Errors
    ///
    /// [`CommandError::NeedsArgument`] when it asks for one.
    pub(crate) fn without_asking(self) -> Result<Option<Command>, CommandError> {
        match self {
            BindingAction::Run(command) => Ok(Some(command)),
            BindingAction::Prompt(_) | BindingAction::Search(_) => Err(CommandError::NeedsArgument),
            BindingAction::Nothing => Ok(None),
        }
    }
}
