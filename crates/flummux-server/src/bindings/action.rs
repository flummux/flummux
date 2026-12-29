//! What a binding does once it is aimed.

use crate::command::{Command, CommandError};
use crate::floating::{Renaming, Searching};

/// What a binding does, once it is aimed at where a client is looking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BindingAction {
    /// Runs a command.
    Run(Command),
    /// Runs commands in order, up to the first that fails.
    Steps(Vec<Command>),
    /// Asks the person for a new name, which only a key can do.
    Prompt(Renaming),
    /// Asks the person for the text of a search, which only a key can do.
    Search(Searching),
    /// Does nothing: there is nothing to run.
    Nothing,
}

impl BindingAction {
    /// The commands to run, in order, where nobody can be asked for an
    /// argument: none when there is nothing to do.
    ///
    /// # Errors
    ///
    /// [`CommandError::NeedsArgument`] when it asks for one.
    pub(crate) fn without_asking(self) -> Result<Vec<Command>, CommandError> {
        match self {
            BindingAction::Run(command) => Ok(vec![command]),
            BindingAction::Steps(commands) => Ok(commands),
            BindingAction::Prompt(_) | BindingAction::Search(_) => Err(CommandError::NeedsArgument),
            BindingAction::Nothing => Ok(Vec::new()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_asking_gives_the_commands_in_order() {
        let two = vec![Command::ListSessions, Command::KillServer];
        for (action, commands) in [
            (BindingAction::Nothing, vec![]),
            (
                BindingAction::Run(Command::ListSessions),
                vec![Command::ListSessions],
            ),
            (BindingAction::Steps(two.clone()), two),
        ] {
            assert_eq!(action.without_asking().unwrap(), commands);
        }
    }
}
