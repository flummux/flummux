//! What each command does and how it is used, in words for a person. The
//! texts are part of the parser's table, so no command is without one.

use super::parse::{Spec, spec_named, specs};
use super::scan::is_help_word;

pub(super) mod buffers;
pub(super) mod panes;
pub(super) mod server;
pub(super) mod sessions;
pub(super) mod windows;

#[cfg(test)]
mod tests;

/// The `-c` of a command that starts a program in a pane.
const START_DIRECTORY: (&str, &str) = (
    "-c DIR",
    "The directory to start in: an absolute path, or a format of one",
);

/// What a command is about, which is how a list of commands is divided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandGroup {
    /// Sessions, and the clients that show them.
    Sessions,
    /// Windows and their layouts.
    Windows,
    /// Panes, and the programs in them.
    Panes,
    /// Paste buffers.
    Buffers,
    /// The config and the options of a session.
    Config,
    /// The server itself.
    Server,
}

impl CommandGroup {
    /// Every group, in the order a list of commands shows them.
    pub const ALL: [CommandGroup; 6] = [
        CommandGroup::Sessions,
        CommandGroup::Windows,
        CommandGroup::Panes,
        CommandGroup::Buffers,
        CommandGroup::Config,
        CommandGroup::Server,
    ];

    /// The heading of the group in a list of commands.
    #[must_use]
    pub fn title(self) -> &'static str {
        match self {
            CommandGroup::Sessions => "Sessions and clients",
            CommandGroup::Windows => "Windows",
            CommandGroup::Panes => "Panes",
            CommandGroup::Buffers => "Paste buffers",
            CommandGroup::Config => "Config",
            CommandGroup::Server => "Server",
        }
    }
}

/// The words that explain a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HelpText {
    /// What the command is about.
    pub group: CommandGroup,
    /// What the command does, in one line without a full stop.
    pub summary: &'static str,
    /// What follows the command's name, one entry for each form; `[""]` for a
    /// command that takes nothing.
    pub usage: &'static [&'static str],
    /// Each flag (with the name of its value) or argument, and what it does.
    pub arguments: &'static [(&'static str, &'static str)],
    /// More to know, in lines of at most 80 columns; empty for most.
    pub details: &'static str,
}

/// A command of the server and its help.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandHelp {
    /// The command word.
    pub name: &'static str,
    /// The short word also accepted for it.
    pub alias: Option<&'static str>,
    /// What it does and how it is used.
    pub text: &'static HelpText,
}

impl From<&Spec> for CommandHelp {
    fn from(spec: &Spec) -> CommandHelp {
        CommandHelp {
            name: spec.name,
            alias: spec.alias,
            text: spec.help,
        }
    }
}

/// The help of every command the server takes, in no particular order.
pub fn command_helps() -> impl Iterator<Item = CommandHelp> {
    specs().map(CommandHelp::from)
}

/// The help of the command `word` names, by its full name or its alias.
#[must_use]
pub fn command_help(word: &str) -> Option<CommandHelp> {
    spec_named(word).map(CommandHelp::from)
}

/// Whether `args`, a command word and its arguments as a shell passed them,
/// ask for the command's help: `--help` or `-h` where the command would read
/// a flag, unless it has that flag. For a word that names no command, only the
/// first argument counts.
#[must_use]
pub fn asks_for_help(args: &[String]) -> bool {
    let Some((name, args)) = args.split_first() else {
        return false;
    };
    match spec_named(name) {
        Some(spec) => spec.asks_for_help(args),
        None => args.first().is_some_and(|word| is_help_word(word)),
    }
}
