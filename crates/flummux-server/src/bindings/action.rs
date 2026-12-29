//! What a binding does once it is aimed.

use crate::command::{Command, CommandError};
use crate::floating::{Renaming, Searching};

/// What a binding does, once it is aimed at where a client is looking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BindingAction {
    /// Runs a command.
    Run(Command),
    /// Runs commands in turn, up to the first that fails.
    RunEach(Vec<Command>),
    /// Asks the person for a new name, which only a key can do.
    Prompt(Renaming),
    /// Asks the person for the text of a search, which only a key can do.
    Search(Searching),
    /// Does nothing: there is nothing to run.
    Nothing,
}

impl BindingAction {
    /// The commands to run, in turn up to the first that fails, where nobody
    /// can be asked for an argument; none when there is nothing to do.
    ///
    /// # Errors
    ///
    /// [`CommandError::NeedsArgument`] when it asks for one.
    pub(crate) fn without_asking(self) -> Result<Vec<Command>, CommandError> {
        match self {
            BindingAction::Run(command) => Ok(vec![command]),
            BindingAction::RunEach(commands) => Ok(commands),
            BindingAction::Prompt(_) | BindingAction::Search(_) => Err(CommandError::NeedsArgument),
            BindingAction::Nothing => Ok(Vec::new()),
        }
    }
}
