//! `flummux help` and `flummux COMMAND --help`: how to use a command, told
//! without a server.

use std::process::ExitCode;

use anyhow::bail;
use clap::{CommandFactory, Parser};
use flummux_server::{CommandHelp, HelpText, command_help};

use crate::{Cli, command};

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

/// An indented line for each of `rows`, its first cell padded to the longest.
fn columns(rows: &[(&str, &str)]) -> impl Iterator<Item = String> {
    let width = rows.iter().map(|(label, _)| label.len()).max();
    let width = width.unwrap_or_default();
    rows.iter()
        .map(move |(label, text)| format!("  {label:width$}  {text}"))
}

#[cfg(test)]
mod tests {
    use flummux_server::command_helps;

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
            "Detach the client that presses the key\n\n\
            Usage: flummux detach-client\nAlias: detach\n\n\
            Only for a key: it is refused from the command line.\n"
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
}
