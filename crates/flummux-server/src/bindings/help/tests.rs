use std::collections::{BTreeMap, BTreeSet};

use super::super::parse::{DIRECTIONS, Spec, parse_command, specs, words};
use super::{HelpText, asks_for_help, command_help, command_helps};

/// The flags named in `usage`, a form of a command's usage.
fn flags_in(usage: &str) -> BTreeSet<String> {
    usage
        .split(|c: char| c.is_whitespace() || "[]|".contains(c))
        .filter(|piece| piece.starts_with('-'))
        .map(str::to_owned)
        .collect()
}

/// The flags that `form`, a form of a command's usage, gives a value.
fn valued_in(form: &str) -> BTreeSet<&str> {
    form.split(['[', ']'])
        .filter_map(|piece| piece.split_once(' '))
        .filter(|(flag, value)| flag.starts_with('-') && !value.is_empty())
        .map(|(flag, _)| flag)
        .collect()
}

/// The flags the parser takes for `spec`'s command.
fn accepted(spec: &Spec) -> BTreeSet<String> {
    let directions = DIRECTIONS.iter().map(|(flag, _)| flag);
    spec.switches
        .iter()
        .chain(spec.valued)
        .chain(directions.filter(|_| spec.directions))
        .map(|flag| (*flag).to_owned())
        .collect()
}

/// The commands in the table of command lines of `reference`, each with the
/// flags its rows show in their first cell.
fn documented_flags(reference: &str) -> BTreeMap<String, BTreeSet<String>> {
    let rows = reference
        .lines()
        .skip_while(|line| *line != "| Command line | Meaning |")
        .skip(2)
        .take_while(|line| !line.is_empty());
    let mut documented: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for row in rows {
        let row = row.trim_start_matches("| ");
        let cell = row.split(" | ").next().unwrap_or(row).replace("\\|", "|");
        let mut command = None;
        for span in cell.split('`').skip(1).step_by(2) {
            let word = span.split(' ').next().unwrap_or(span);
            if word.starts_with(char::is_alphabetic) && word.contains('-') {
                command = Some(word.to_owned());
            } else if !span.starts_with('-') {
                continue;
            }
            let name = command.clone().expect("a command before its flags");
            let letters = flags_in(span)
                .iter()
                .flat_map(|cluster| cluster.chars().skip(1).collect::<Vec<_>>())
                .map(|letter| format!("-{letter}"))
                .collect::<Vec<_>>();
            documented.entry(name).or_default().extend(letters);
        }
    }
    documented
}

#[test]
fn every_command_says_what_it_does_and_how_it_is_used() {
    for help in command_helps() {
        let HelpText { summary, usage, .. } = help.text;
        assert!(!summary.is_empty() && !summary.contains('\n'), "{help:?}");
        assert!(!usage.is_empty(), "{help:?}");
    }
    assert_eq!(command_helps().count(), specs().count());
}

#[test]
fn the_help_lists_the_flags_the_parser_takes() {
    for spec in specs() {
        let HelpText {
            usage, arguments, ..
        } = spec.help;
        let listed: BTreeSet<String> = arguments
            .iter()
            .filter_map(|(label, _)| label.split(' ').next())
            .filter(|word| word.starts_with('-'))
            .map(str::to_owned)
            .collect();
        assert_eq!(listed, accepted(spec), "arguments of {}", spec.name);
        let used = flags_in(&usage.join(" "));
        assert_eq!(used, accepted(spec), "usage of {}", spec.name);
    }
}

#[test]
fn the_help_says_which_flags_take_a_value() {
    for spec in specs() {
        for (label, text) in spec.help.arguments {
            assert!(!text.is_empty(), "{} {label}", spec.name);
            let used = spec.help.usage.iter().any(|form| form.contains(*label));
            assert!(used, "{}: {label} is not in the usage", spec.name);
            if let Some((flag, _)) = label.split_once(' ') {
                assert!(spec.valued.contains(&flag), "{} {label}", spec.name);
            } else if label.starts_with('-') {
                assert!(!spec.valued.contains(label), "{} {label}", spec.name);
            }
        }
    }
}

#[test]
fn every_form_of_the_usage_gives_a_value_to_the_flags_that_take_one() {
    for spec in specs() {
        for form in spec.help.usage {
            let flags = flags_in(form);
            let valued: BTreeSet<&str> = flags
                .iter()
                .map(String::as_str)
                .filter(|flag| spec.valued.contains(flag))
                .collect();
            assert_eq!(valued_in(form), valued, "{} {form}", spec.name);
        }
    }
}

#[test]
fn the_help_says_that_the_newest_buffer_is_the_newest_automatic_one() {
    for help in command_helps() {
        for (label, text) in help.text.arguments {
            assert!(
                !text.contains("newest") || text.contains("newest automatic"),
                "{} {label}: {text}",
                help.name
            );
        }
    }
}

#[test]
fn the_help_lists_the_arguments_the_parser_takes() {
    for spec in specs() {
        let named: Vec<_> = spec
            .help
            .arguments
            .iter()
            .map(|(label, _)| *label)
            .filter(|label| !label.starts_with('-'))
            .collect();
        if spec.positionals == usize::MAX {
            let open = named.iter().any(|label| label.ends_with("..."));
            assert!(open, "{}", spec.name);
        } else {
            assert_eq!(named.len(), spec.positionals, "{}", spec.name);
        }
    }
}

#[test]
fn a_command_is_found_by_its_name_and_its_alias() {
    let by_alias = command_help("lsp").expect("an alias");
    assert_eq!((by_alias.name, by_alias.alias), ("list-panes", Some("lsp")));
    assert_eq!(command_help("list-panes"), Some(by_alias));
    assert_eq!(command_help("list-p"), None);
}

#[test]
fn no_two_commands_share_a_word() {
    let mut seen = BTreeSet::new();
    for help in command_helps() {
        for word in [Some(help.name), help.alias].into_iter().flatten() {
            assert!(seen.insert(word), "{word} names two commands");
        }
    }
}

#[test]
fn the_configuration_reference_lists_the_same_commands_and_flags() {
    const REFERENCE: &str = include_str!("../../../../../docs/configuration.md");
    let documented = documented_flags(REFERENCE);
    let parsed: BTreeMap<_, _> = specs()
        .map(|spec| (spec.name.to_owned(), accepted(spec)))
        .collect();
    assert_eq!(documented, parsed);
    for alias in specs().filter_map(|spec| spec.alias) {
        assert!(
            REFERENCE.contains(&format!("`{alias}`")),
            "{alias} is not documented"
        );
    }
}

#[test]
fn a_help_word_asks_for_help_where_a_flag_is_read() {
    for line in [
        &["list-panes", "--help"][..],
        &["lsp", "-h"],
        &["list-panes", "-a", "--help"],
        &["list-panes", "-F", "x", "-h"],
        &["split-window", "--help"],
        &["split-window", "-h", "--help"],
        &["send-keys", "--help"],
        &["kill-server", "-h"],
        &["nonsense", "--help"],
        &["nonsense", "-h"],
    ] {
        assert!(asks_for_help(&words(line)), "{line:?}");
    }
}

#[test]
fn a_help_word_elsewhere_is_what_it_was() {
    for line in [
        &["split-window", "-h"][..],
        &["join-pane", "-h"],
        &["move-pane", "-dh"],
        &["send-keys", "less", "--help"],
        &["send-keys", "--", "--help"],
        &["respawn-pane", "-k", "ls", "--help"],
        &["list-panes", "-F", "--help"],
        &["rename-window", "-t", "-h"],
        &["list-panes", "-x", "--help"],
        &["list-panes", "-ah"],
        &["list-panes", "--helpful"],
        &["lsp", "-?"],
        &["nonsense", "-?"],
        &["list-panes"],
        &["nonsense", "x", "--help"],
        &[],
    ] {
        assert!(!asks_for_help(&words(line)), "{line:?}");
    }
}

#[test]
fn a_key_cannot_ask_for_help() {
    let err = parse_command("list-panes --help").expect_err("no command");
    assert_eq!(err.to_string(), "unknown flag -- for list-panes");
}
