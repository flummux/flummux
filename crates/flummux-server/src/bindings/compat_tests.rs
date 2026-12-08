//! What the command lines in use today mean. They are the proof that a change
//! to the command-line grammar keeps every one of them working.

use std::path::PathBuf;

use flummux_config::{Config, Table};

use super::lex::quote;
use super::parse::{CommandLineError, parse_args, parse_command};
use super::{Binding, KeyTable, PanePattern, SendKey, TableId};
use crate::command::{Direction, PaneTarget};
use crate::keys::Key;

fn key(name: &str) -> Key {
    name.parse().expect("a valid key name")
}

fn keys(names: &[&str]) -> Binding {
    Binding::SendKeys(names.iter().map(|n| SendKey::Key(key(n))).collect())
}

fn text(words: &[&str]) -> Binding {
    Binding::SendKeys(words.iter().map(|w| SendKey::Text((*w).into())).collect())
}

fn towards(direction: Direction) -> Binding {
    Binding::SelectPane(PaneTarget::Towards(direction))
}

fn if_pane(pattern: &str, then: Binding, otherwise: Binding) -> Binding {
    Binding::IfPaneCommand {
        pattern: PanePattern::new(pattern).expect("a valid pattern"),
        then: Box::new(then),
        otherwise: Some(Box::new(otherwise)),
    }
}

fn strings(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| (*w).to_owned()).collect()
}

/// The directions the Neovim-style bindings cross panes in, with the key each
/// one sends to a pane that handles it itself and the flag selecting the pane.
const CROSSINGS: [(&str, &str, Direction); 4] = [
    ("C-h", "-L", Direction::Left),
    ("C-j", "-D", Direction::Down),
    ("C-k", "-U", Direction::Up),
    ("C-l", "-R", Direction::Right),
];

#[test]
fn command_lines_from_the_docs_keep_their_meaning() {
    let table = vec![
        ("resize-pane -U 5", Binding::ResizePane(Direction::Up, 5)),
        ("resize-pane -R 5", Binding::ResizePane(Direction::Right, 5)),
        ("resize-pane -D 5", Binding::ResizePane(Direction::Down, 5)),
        ("resize-pane -L 5", Binding::ResizePane(Direction::Left, 5)),
        ("resize-pane -U", Binding::ResizePane(Direction::Up, 1)),
        ("break-pane -d", Binding::BreakPane { focus: false }),
        ("killp", Binding::KillPane(None)),
        ("select-pane -l", Binding::SelectPane(PaneTarget::Last)),
        ("send-prefix -2", Binding::SendPrefix { second: true }),
        ("send-keys C-w s", keys(&["C-w", "s"])),
        ("send-keys C-w v", keys(&["C-w", "v"])),
        ("send-keys -l -- -n", text(&["-n"])),
        (
            "source-file ~/other.toml",
            Binding::SourceFile(Some(PathBuf::from("~/other.toml"))),
        ),
        (
            r"if-pane-command '^(nvim|fzf)$' 'send-keys C-\' 'select-pane -l'",
            if_pane(
                "^(nvim|fzf)$",
                keys(&[r"C-\"]),
                Binding::SelectPane(PaneTarget::Last),
            ),
        ),
    ];
    let lines: Vec<(String, Binding)> = [
        "^(nvim|fzf)$",
        "^g?(view|l?n?vim?x?|fzf)(diff)?$",
        "^n?vim$",
    ]
    .iter()
    .flat_map(|pattern| {
        CROSSINGS.iter().map(move |(sent, flag, direction)| {
            (
                format!("if-pane-command '{pattern}' 'send-keys {sent}' 'select-pane {flag}'"),
                if_pane(pattern, keys(&[sent]), towards(*direction)),
            )
        })
    })
    .collect();
    for (line, binding) in table {
        assert_eq!(parse_command(line), Ok(binding), "{line:?}");
    }
    for (line, binding) in lines {
        assert_eq!(parse_command(&line), Ok(binding), "{line:?}");
    }
    let vim_crossing =
        r"if-pane-command '^g?(view|l?n?vim?x?|fzf)(diff)?$' 'send-keys C-\' 'select-pane -l'";
    assert_eq!(
        parse_command(vim_crossing),
        Ok(if_pane(
            "^g?(view|l?n?vim?x?|fzf)(diff)?$",
            keys(&[r"C-\"]),
            Binding::SelectPane(PaneTarget::Last)
        ))
    );
}

#[test]
fn default_command_lines_keep_their_meaning() {
    let config = Config::default();
    let defaults = KeyTable::defaults();
    for spec in config.bindings().expect("the defaults are valid") {
        let Some(command) = &spec.command else {
            continue;
        };
        let table = match &spec.table {
            Table::Prefix => TableId::PREFIX,
            Table::Root => TableId::ROOT,
            Table::Named(name) => defaults.table_named(name).expect("a default table"),
        };
        let bound = defaults
            .get(table, &key(&spec.key))
            .expect("a default binding is in the table");
        assert_eq!(
            parse_command(command).as_ref(),
            Ok(&bound.binding),
            "{} {command:?}",
            spec.key
        );
    }
    let actions = [
        ("source-file", Binding::SourceFile(None)),
        ("kill-pane", Binding::KillPane(None)),
        ("break-pane", Binding::BreakPane { focus: true }),
        (
            "select-pane -t :.-",
            Binding::SelectPane(PaneTarget::Previous),
        ),
    ];
    for (line, binding) in actions {
        assert_eq!(parse_command(line), Ok(binding), "{line:?}");
    }
}

#[test]
fn argument_lists_keep_their_meaning() {
    let table: [(&[&str], Binding); 15] = [
        (&["select-pane", "-L"], towards(Direction::Left)),
        (&["select-pane", "-D"], towards(Direction::Down)),
        (&["select-pane", "-U"], towards(Direction::Up)),
        (&["select-pane", "-R"], towards(Direction::Right)),
        (
            &["select-pane", "-l"],
            Binding::SelectPane(PaneTarget::Last),
        ),
        (
            &["split-window", "-h"],
            Binding::SplitPane(crate::command::Axis::LeftRight),
        ),
        (&["kill-pane"], Binding::KillPane(None)),
        (&["send-keys", "x"], keys(&["x"])),
        (&["send-keys", "zz", "Enter"], {
            Binding::SendKeys(vec![SendKey::Text("zz".into()), SendKey::Key(key("Enter"))])
        }),
        (
            &["display-message", "hello"],
            Binding::DisplayMessage("hello".into()),
        ),
        (
            &["source-file", "/a b.toml"],
            Binding::SourceFile(Some(PathBuf::from("/a b.toml"))),
        ),
        (
            &["display-message", "it's \"x\""],
            Binding::DisplayMessage("it's \"x\"".into()),
        ),
        (&["send-keys", "a b"], text(&["a b"])),
        (&["send-keys", "C-\\"], keys(&[r"C-\"])),
        (
            &["if-pane-command", "vim", "send-keys 'a b'"],
            Binding::IfPaneCommand {
                pattern: PanePattern::new("vim").expect("a valid pattern"),
                then: Box::new(text(&["a b"])),
                otherwise: None,
            },
        ),
    ];
    for (words, binding) in table {
        assert_eq!(parse_args(&strings(words)), Ok(binding), "{words:?}");
    }
}

/// The rows of [`inputs_whose_meaning_changes`] that change because flags now
/// combine, each at most once, and end at the first argument or `--`, as
/// tmux's do.
fn flag_changes() -> [(&'static str, Result<Binding, CommandLineError>); 9] {
    [
        // Was a resize up by 5: flags end at the first argument.
        (
            "resize-pane 5 -U",
            Err(CommandLineError::BadArgument {
                command: "resize-pane",
                argument: "-U".into(),
            }),
        ),
        // Was the text `Up`, sent literally.
        (
            "send-keys Up -l",
            Ok(Binding::SendKeys(vec![
                SendKey::Key(key("Up")),
                SendKey::Text("-l".into()),
            ])),
        ),
        // Was the message `a b`.
        (
            "display-message a -- b",
            Ok(Binding::DisplayMessage("a -- b".into())),
        ),
        // Was the unknown flag `-la`.
        (
            "send-keys ls -la Enter",
            Ok(Binding::SendKeys(vec![
                SendKey::Text("ls".into()),
                SendKey::Text("-la".into()),
                SendKey::Key(key("Enter")),
            ])),
        ),
        // Was a bad argument `-h`.
        (
            "split-window -h -h",
            Err(CommandLineError::RepeatedFlag {
                command: "split-window",
                flag: "-h",
            }),
        ),
        // Was a bad argument `-v`.
        (
            "split-window -h -v",
            Err(CommandLineError::ConflictingFlags {
                command: "split-window",
                flag: "-v",
                with: "-h",
            }),
        ),
        // Was a bad argument `-L`.
        (
            "select-pane -t :.+ -L",
            Err(CommandLineError::ConflictingFlags {
                command: "select-pane",
                flag: "-L",
                with: "-t",
            }),
        ),
        // Was the unknown flag `-t:.+`.
        (
            "select-pane -t:.+",
            Ok(Binding::SelectPane(PaneTarget::Next)),
        ),
        // Was the unknown flag `-hx`.
        (
            "split-window -hx",
            Err(CommandLineError::UnknownFlag {
                command: "split-window",
                flag: "-x".into(),
            }),
        ),
    ]
}

/// The kinds of input this grammar reads differently from the one before
/// issue #63, one row for each kind, and what they mean now. Everything else
/// in this module keeps its meaning.
#[test]
fn inputs_whose_meaning_changes() {
    let lines = [
        // Was the text `C-\\`.
        (r"send-keys C-\\", Ok(keys(&[r"C-\"]))),
        // Was the text `a\tb`, with a backslash.
        (
            r"display-message a\tb",
            Ok(Binding::DisplayMessage("a\tb".into())),
        ),
        // Was the pattern `\d`.
        (
            r#"if-pane-command "\d" kill-pane"#,
            Ok(Binding::IfPaneCommand {
                pattern: PanePattern::new("d").expect("a valid pattern"),
                then: Box::new(Binding::KillPane(None)),
                otherwise: None,
            }),
        ),
        // Was the text `\4`.
        (
            r"send-keys \4",
            Err(CommandLineError::BadEscape(r"\4".into())),
        ),
        // Were the text `;` and the message `a;b`.
        ("send-keys ;", Err(CommandLineError::Sequence)),
        ("display-message a;b", Err(CommandLineError::Sequence)),
    ];
    for (line, meaning) in lines.into_iter().chain(flag_changes()) {
        assert_eq!(parse_command(line), meaning, "{line:?}");
    }
    let argv: [(&[&str], _); 2] = [
        // Was the text `a\;`.
        (&["send-keys", r"a\;"], Ok(text(&["a;"]))),
        // Was the text `;`.
        (&["send-keys", ";"], Err(CommandLineError::Sequence)),
    ];
    for (words, meaning) in argv {
        assert_eq!(parse_args(&strings(words)), meaning, "{words:?}");
    }
}

/// `if-pane-command p{depth} "<the line one level less deep>" kill-pane`,
/// down to `select-pane -L`, each inner line double-quoted with [`quote`].
pub(super) fn nested_line(depth: usize) -> String {
    (1..=depth).fold("select-pane -L".to_owned(), |line, level| {
        format!("if-pane-command p{level} {} kill-pane", quote(&line))
    })
}

#[test]
fn if_pane_command_nests_to_any_depth() {
    let expected = (1..=8).fold(towards(Direction::Left), |then, level| {
        let pattern = PanePattern::new(&format!("p{level}")).expect("a valid pattern");
        Binding::IfPaneCommand {
            pattern,
            then: Box::new(then),
            otherwise: Some(Box::new(Binding::KillPane(None))),
        }
    });
    assert_eq!(parse_command(&nested_line(8)), Ok(expected));
}

#[test]
fn reference_examples_mean_what_the_docs_say() {
    let nested = if_pane(
        "^n?vim$",
        keys(&["C-w"]),
        Binding::IfPaneCommand {
            pattern: PanePattern::new("fzf").expect("a valid pattern"),
            then: Box::new(keys(&["C-c"])),
            otherwise: Some(Box::new(Binding::DisplayMessage("not vim or fzf".into()))),
        },
    );
    let display = |message: &str| Binding::DisplayMessage(message.into());
    let examples = [
        (r#"display-message "say \"hi\"""#, display("say \"hi\"")),
        (
            r#"display-message "it's \"done\"""#,
            display("it's \"done\""),
        ),
        (r"send-keys C-\ C-n", keys(&["C-\\", "C-n"])),
        (r"send-keys -l \;", text(&[";"])),
        (r#"send-keys -l "tab:\t.""#, text(&["tab:\t."])),
        (
            r#"if-pane-command '^n?vim$' 'send-keys C-w' "if-pane-command fzf 'send-keys C-c' \"display-message 'not vim or fzf'\"" "#,
            nested,
        ),
        ("display-message 'two  spaces'", display("two  spaces")),
    ];
    for (line, expected) in examples {
        assert_eq!(parse_command(line), Ok(expected), "{line}");
    }
}
