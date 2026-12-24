//! Tests of environment variables in the formats of bindings, and of the
//! command lines that never read them.

use super::parse::{parse_command, parse_line, words};
use super::*;
use crate::floating::tree::Item;
use crate::format::{Environment, Scope};
use crate::settings::ServerConfig;

/// The variables the bindings here read.
fn environment() -> Environment {
    [("NAME", "val")].into_iter().collect()
}

/// The binding `line`, a line of the configuration, stands for.
fn configured(line: &str) -> Result<Binding, CommandLineError> {
    parse_line(line, Some(&environment()))
}

/// The binding of a `display-message` of the configuration that shows
/// `text`.
fn message(text: &str) -> Binding {
    let format = Format::parse_in(text, Scope::Pane, "display-message", Some(&environment()));
    displaying(format.unwrap())
}

#[test]
fn a_binding_expands_its_formats_at_any_depth() {
    assert_eq!(
        configured("display-message '$NAME' \"${NAME}\""),
        Ok(message("$NAME ${NAME}"))
    );
    assert_ne!(
        configured("display-message $NAME"),
        parse_command("display-message $NAME")
    );
    let branch = configured("if-pane-command vim 'display-message $NAME'").unwrap();
    assert_eq!(branch.leaves(), [&message("$NAME")]);
    let tree = |environment: Option<&Environment>| match parse_line(
        "choose-tree -F '#S $NAME'",
        environment,
    ) {
        Ok(Binding::ChooseTree(options)) => options.format().clone(),
        other => panic!("{other:?}"),
    };
    for environment in [Some(&environment()), None] {
        let format = Format::parse_in("#S $NAME", Scope::Pane, "choose-tree", environment);
        assert_eq!(tree(environment), format.unwrap());
    }
    assert_ne!(tree(Some(&environment())), tree(None));
}

#[test]
fn a_binding_leaves_the_groups_of_a_replacement_alone() {
    let format = r"#{s!^$NAME(/|$)!~\1!:pane_current_path}";
    assert_eq!(
        configured(&format!("display-message '{format}'")),
        Ok(message(format))
    );
}

#[test]
fn a_template_expands_when_a_line_is_chosen_only_if_the_config_holds_it() {
    let chosen = |tree: Result<Binding, CommandLineError>| match tree {
        Ok(Binding::ChooseTree(options)) => options
            .template()
            .unwrap()
            .binding_for(Item::Pane(PaneId(7))),
        other => panic!("{other:?}"),
    };
    let template = "display-message '$NAME %%'";
    let config = configured(&format!("choose-tree \"{template}\""));
    assert_eq!(chosen(config), Ok(message("$NAME %7")));
    let typed = parse_args(&words(&["choose-tree", template]));
    assert_eq!(chosen(typed), Ok(display("$NAME %7")));
}

#[test]
fn what_is_not_a_format_keeps_its_dollar() {
    for line in [
        "send-keys $NAME ${NAME:-x} $$",
        "set-option @x $NAME",
        "rename-window $NAME",
        "source-file /$NAME",
        "respawn-pane echo $NAME",
        "if-pane-command '^$NAME$' next-window",
    ] {
        let binding = configured(line);
        assert!(binding.is_ok(), "{line}: {binding:?}");
        assert_eq!(binding, parse_command(line), "{line}");
    }
}

#[test]
fn a_command_line_from_a_shell_never_reads_the_environment() {
    let table = [
        ("$NAME", vec!["display-message", "$NAME"]),
        ("$NAME", vec!["display-message", "-p", "$NAME"]),
        ("$NAME", vec!["list-sessions", "-F", "$NAME"]),
        ("$NAME", vec!["list-windows", "-F", "$NAME"]),
        ("$NAME", vec!["list-panes", "-F", "$NAME"]),
        ("$NAME", vec!["choose-tree", "-F", "$NAME"]),
        ("/$NAME", vec!["new-window", "-c", "/$NAME"]),
        ("/$NAME", vec!["respawn-pane", "-c", "/$NAME"]),
        ("/$NAME", vec!["split-window", "-c", "/$NAME"]),
    ];
    for (format, line) in table {
        let binding = parse_args(&words(&line)).unwrap();
        let written = Format::parse(format, Scope::Session, "x").unwrap();
        assert_eq!(binding.own_format(), Some(&written), "{line:?}");
    }
    let branch = parse_args(&words(&["if-pane-command", "vim", "display-message $NAME"]));
    assert_eq!(branch.unwrap().leaves(), [&display("$NAME")]);
}

/// The commands whose `-c` names a start directory.
const STARTING: [&str; 3] = ["new-window", "respawn-pane", "split-window"];

#[test]
fn a_start_directory_reads_the_environment_only_in_the_config() {
    for command in STARTING {
        let line = format!("{command} -c '/$NAME'");
        let format = Format::parse_in("/$NAME", Scope::Pane, command, Some(&environment()));
        let binding = configured(&line).unwrap();
        assert_eq!(binding.own_format(), Some(&format.unwrap()), "{line}");
        assert_ne!(Ok(binding), parse_command(&line), "{line}");

        let relative = format!("{command} -c '$NAME/src'");
        assert!(configured(&relative).is_ok(), "{relative}");
        assert_eq!(
            parse_command(&relative).unwrap_err().to_string(),
            format!("invalid argument \"$NAME/src\" for {command}")
        );
    }
}

/// `toml` resolved in an environment that holds nothing, or the text of the
/// error it gives.
fn resolved(toml: &str) -> Result<ServerConfig, String> {
    let config = flummux_config::parse(toml).unwrap();
    ServerConfig::resolve_in(&config, None, &Environment::default())
        .map_err(|error| error.to_string())
}

#[test]
fn a_binding_warns_once_of_each_unset_variable() {
    let table: [(&str, &str, &str, &[&str]); 9] = [
        ("bindings", "m", "display-message '$NOPE $NOPE'", &["NOPE"]),
        (
            "root-bindings",
            "M-m",
            "if-pane-command vim 'display-message $NOPE'",
            &["NOPE"],
        ),
        (
            "bindings",
            "t",
            "choose-tree -F '$A' \"display-message '$B %%'\"",
            &["A", "B"],
        ),
        ("bindings", "k", "send-keys $NOPE", &[]),
        ("bindings", "c", "new-window -c '/$NOPE'", &["NOPE"]),
        ("bindings", "s", "split-window -c '/$NOPE'", &["NOPE"]),
        (
            "bindings",
            "w",
            "choose-tree \"split-window -t '%%' -c '/$NOPE'\"",
            &["NOPE"],
        ),
        ("bindings", "r", "respawn-pane -c '/$NOPE'", &["NOPE"]),
        (
            "bindings",
            "i",
            "if-pane-command vim \"respawn-pane -c '/$NOPE'\"",
            &["NOPE"],
        ),
    ];
    for (table, key, command, unset) in table {
        let warnings: Vec<_> = unset
            .iter()
            .map(|name| format!("[{table}] \"{key}\": environment variable {name} is not set"))
            .collect();
        let config = resolved(&format!("[{table}]\n\"{key}\" = '''{command}'''\n"));
        assert_eq!(config.unwrap().warnings(), warnings, "{command}");
    }
}

#[test]
fn a_malformed_reference_is_an_error_at_its_binding() {
    assert_eq!(
        resolved("[bindings]\nm = \"display-message '${NOPE:-x}'\"\n").unwrap_err(),
        "[bindings] \"m\": invalid environment variable ${NOPE:-x}: write ${NAME}, or $$ for a $"
    );
}
