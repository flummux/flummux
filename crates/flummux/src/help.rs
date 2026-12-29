//! `flummux help` and `flummux COMMAND --help`: how to use a command, told
//! without a server.

use std::process::ExitCode;

use anyhow::bail;
use clap::{CommandFactory, Parser};
use flummux_server::{CommandGroup, CommandHelp, HelpText, command_help, command_helps};

use crate::{Cli, command};

/// The heading over the server commands in the help of `flummux` itself.
const HEADING: &str = "Server commands, which need a running server and do not start one:";
/// What follows them.
const CLOSING_NOTE: &str = "\
`flummux help COMMAND` or `flummux COMMAND --help` shows how to use a command.
Give -L before a server command. Without it, one run inside a pane goes to the
pane's own server.";

/// Writes to stdout the help of the command `word` names, by its name or its
/// alias, or without one the help of `flummux` itself.
pub(crate) fn show(word: Option<&str>) -> anyhow::Result<ExitCode> {
    command::write_output(&text(word)?)?;
    Ok(ExitCode::SUCCESS)
}

/// What [`show`] writes.
fn text(word: Option<&str>) -> anyhow::Result<String> {
    let Some(word) = word else {
        return clap_help(&["flummux", "--help"]);
    };
    if let Some(help) = command_help(word) {
        return Ok(layout(&help));
    }
    if Cli::command().find_subcommand(word).is_some() {
        return clap_help(&["flummux", word, "--help"]);
    }
    bail!("unknown command: {word}")
}

/// The help clap answers `command_line` with, as plain text.
fn clap_help(command_line: &[&str]) -> anyhow::Result<String> {
    match Cli::try_parse_from(command_line) {
        Err(help) if !help.use_stderr() => Ok(help.render().to_string()),
        Err(err) => Err(err.into()),
        Ok(_) => bail!("no help for {}", command_line.join(" ")),
    }
}

/// The help of a server command as text: its summary, its usage, its alias,
/// its arguments and its details, each part only if there is any of it.
fn layout(help: &CommandHelp) -> String {
    let HelpText {
        summary,
        usage,
        arguments,
        details,
        ..
    } = help.text;
    let mut lines = vec![(*summary).to_owned(), String::new()];
    let leads = std::iter::once("Usage:").chain(std::iter::repeat("      "));
    lines.extend(leads.zip(*usage).map(|(lead, form)| {
        let line = format!("{lead} flummux {} {form}", help.name);
        line.trim_end().to_owned()
    }));
    lines.extend(help.alias.map(|alias| format!("Alias: {alias}")));
    if !arguments.is_empty() {
        lines.extend([String::new(), "Arguments:".to_owned()]);
        lines.extend(columns(arguments));
    }
    if !details.is_empty() {
        lines.extend([String::new(), (*details).to_owned()]);
    }
    lines.join("\n") + "\n"
}

/// Every server command with its alias and its summary, by group, under a
/// heading and with a note on their use. Without a final newline.
pub(crate) fn server_commands() -> String {
    let mut commands: Vec<CommandHelp> = command_helps().collect();
    commands.sort_by_key(|help| help.name);
    let width = commands.iter().map(|help| help.name.len()).max();
    let width = width.unwrap_or_default();
    let mut text = format!("{HEADING}\n\n");
    for group in CommandGroup::ALL {
        text += group.title();
        text += ":\n";
        for help in commands.iter().filter(|help| help.text.group == group) {
            text += &row(help.name, width, help.text.summary);
            text += &help
                .alias
                .map_or(String::new(), |a| format!(" [alias: {a}]"));
            text += "\n";
        }
        text += "\n";
    }
    text + CLOSING_NOTE
}

/// An indented line for each of `rows`, its first cell padded to the longest.
fn columns(rows: &[(&str, &str)]) -> impl Iterator<Item = String> {
    let width = rows.iter().map(|(label, _)| label.len()).max();
    let width = width.unwrap_or_default();
    rows.iter()
        .map(move |(label, text)| row(label, width, text))
}

/// `label`, indented and padded to `width`, and `text` beside it.
fn row(label: &str, width: usize, text: &str) -> String {
    format!("  {label:width$}  {text}")
}

#[cfg(test)]
mod tests {
    use flummux_server::{CommandGroup, command_helps};

    use super::*;

    #[test]
    fn a_commands_help_shows_its_usage_alias_and_arguments() {
        let expected = "\
List the panes of a window

Usage: flummux list-panes [-a] [-s] [-F FORMAT] [-t WINDOW]
Alias: lsp

Arguments:
  -a         Every pane of every session; not with -s or -t
  -s         Every pane of the window's session
  -F FORMAT  What each line says, as a format
  -t WINDOW  The window to list (default: the current one)
";
        assert_eq!(text(Some("list-panes")).unwrap(), expected);
        assert_eq!(text(Some("lsp")).unwrap(), expected);
    }

    #[test]
    fn forms_line_up_and_empty_parts_are_left_out() {
        let switch = text(Some("switch-client")).unwrap();
        let forms = "\nUsage: flummux switch-client -t SESSION\n       \
            flummux switch-client -T TABLE\nAlias: switchc\n";
        assert!(switch.contains(forms), "{switch}");
        assert_eq!(
            text(Some("kill-server")).unwrap(),
            "Stop the server and every program in it\n\nUsage: flummux kill-server\n"
        );
        assert_eq!(
            text(Some("detach-client")).unwrap(),
            "Detach a client, or every client of a session\n\n\
            Usage: flummux detach-client [-s SESSION]\nAlias: detach\n\n\
            Arguments:\n  -s SESSION  Detach every client of this session\n\n\
            Without -s, a key detaches the client that pressed it. The command line\n\
            detaches the one used last in the current session, or in any if it has none.\n"
        );
    }

    #[test]
    fn no_line_of_a_commands_help_is_wider_than_80_columns() {
        for help in command_helps() {
            for line in layout(&help).lines() {
                assert!(line.chars().count() <= 80, "{}: {line}", help.name);
            }
        }
    }

    #[test]
    fn the_binarys_own_commands_have_the_help_clap_gives_them() {
        for word in ["new-session", "attach-session", "mcp", "help", "server"] {
            // `fx`: the text says `flummux` whatever the file is called.
            let clap = Cli::try_parse_from(["fx", word, "--help"]).expect_err("help");
            assert_eq!(text(Some(word)).unwrap(), clap.render().to_string());
        }
        assert_eq!(
            text(Some("new")).unwrap(),
            text(Some("new-session")).unwrap()
        );
    }

    #[test]
    fn an_unknown_command_has_no_help() {
        for word in ["nonsense", "", "-h", "--help"] {
            let err = text(Some(word)).expect_err("no command");
            assert_eq!(err.to_string(), format!("unknown command: {word}"));
        }
    }

    #[test]
    fn no_server_command_is_hidden_by_one_of_the_binarys_own() {
        let cli = Cli::command();
        for help in command_helps() {
            for word in [Some(help.name), help.alias].into_iter().flatten() {
                assert!(cli.find_subcommand(word).is_none(), "{word}");
            }
        }
    }

    #[test]
    fn the_top_level_help_lists_every_command_on_one_line() {
        let help = text(None).unwrap();
        for command in command_helps() {
            let alias = command
                .alias
                .map(|a| format!(" [alias: {a}]"))
                .unwrap_or_default();
            let line = format!("  {:<15}  {}{alias}", command.name, command.text.summary);
            assert!(help.lines().any(|l| l == line), "{line}");
        }
        for own in [
            "  new-session     Create a session and attach to it (the default) [alias: new]",
            "  attach-session  Attach to an existing session [aliases: attach, a]",
            "  mcp             Serve flummux's agent tools over MCP on stdin and stdout",
            "  help            Print this help, or the help of one command",
        ] {
            assert!(help.lines().any(|l| l == own), "{own}\n{help}");
        }
        assert!(!help.contains("Run the server in the foreground"));
    }

    #[test]
    fn the_server_commands_are_grouped_and_in_order() {
        let help = server_commands();
        let titles: Vec<_> = help
            .lines()
            .filter(|l| {
                CommandGroup::ALL
                    .iter()
                    .any(|g| *l == format!("{}:", g.title()))
            })
            .collect();
        assert_eq!(
            titles,
            [
                "Sessions and clients:",
                "Windows:",
                "Panes:",
                "Paste buffers:",
                "Config:",
                "Server:",
            ]
        );
        let buffers = "Paste buffers:\n  \
            delete-buffer    Delete a paste buffer [alias: deleteb]\n  list-buffers ";
        assert!(help.contains(buffers), "{help}");
        let heading = "Server commands, which need a running server and do not start one:\n\n";
        assert!(help.starts_with(heading), "{help}");
        let note = "\n\n`flummux help COMMAND` or `flummux COMMAND --help` shows how to use a command.\n\
            Give -L before a server command. Without it, one run inside a pane goes to the\n\
            pane's own server.";
        assert!(help.ends_with(note), "{help}");
    }

    #[test]
    fn the_top_level_help_is_one_text_80_columns_wide() {
        let help = text(None).unwrap();
        for args in [["flummux", "-h"], ["flummux", "--help"], ["fx", "--help"]] {
            let clap = Cli::try_parse_from(args).expect_err("help");
            assert_eq!(clap.render().to_string(), help);
        }
        for line in help.lines() {
            assert!(line.chars().count() <= 80, "{line}");
        }
    }

    #[test]
    fn the_long_entries_keep_their_detail_in_their_own_help() {
        let mcp = text(Some("mcp")).unwrap();
        assert!(mcp.contains("`[agents]`"), "{mcp}");
        let new = text(Some("new-session")).unwrap();
        assert!(new.contains("With `-A`, attach"), "{new}");
    }
}
