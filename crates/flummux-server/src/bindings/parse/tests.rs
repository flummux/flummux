use super::*;

fn path(p: &str) -> PathBuf {
    PathBuf::from(p)
}

#[test]
fn parses_every_form() {
    use Binding::{Detach, NewWindow, SelectPane, SelectWindow, SplitPane, ZoomPane};
    let table = [
        ("split-window", SplitPane(Axis::TopBottom)),
        ("split-window -v", SplitPane(Axis::TopBottom)),
        ("split-window -h", SplitPane(Axis::LeftRight)),
        ("select-window -t :=3", SelectWindow(WindowTarget::Index(3))),
        ("select-window -t 3", SelectWindow(WindowTarget::Index(3))),
        ("select-window -t :3", SelectWindow(WindowTarget::Index(3))),
        ("next-window", SelectWindow(WindowTarget::Next)),
        ("previous-window", SelectWindow(WindowTarget::Previous)),
        ("last-window", SelectWindow(WindowTarget::Last)),
        ("last-pane", SelectPane(PaneTarget::Last)),
        ("select-pane -t :.+", SelectPane(PaneTarget::Next)),
        ("select-pane -t :.-", SelectPane(PaneTarget::Previous)),
        ("select-pane -l", SelectPane(PaneTarget::Last)),
        (
            "select-pane -U",
            SelectPane(PaneTarget::Towards(Direction::Up)),
        ),
        (
            "select-pane -R",
            SelectPane(PaneTarget::Towards(Direction::Right)),
        ),
        ("resize-pane -L", Binding::ResizePane(Direction::Left, 1)),
        ("resize-pane -U 5", Binding::ResizePane(Direction::Up, 5)),
        (
            "resize-pane -D 1000",
            Binding::ResizePane(Direction::Down, 1000),
        ),
        ("resize-pane -Z", ZoomPane),
        ("new-window", NewWindow),
        ("kill-pane", Binding::KillPane),
        ("break-pane", Binding::BreakPane { focus: true }),
        ("break-pane -d", Binding::BreakPane { focus: false }),
        ("send-prefix", Binding::SendPrefix { second: false }),
        ("send-prefix -2", Binding::SendPrefix { second: true }),
        ("source-file", Binding::SourceFile(None)),
        (
            "display-message hello 'big world'",
            Binding::DisplayMessage("hello big world".into()),
        ),
        (
            "source-file '/a b.toml'",
            Binding::SourceFile(Some(path("/a b.toml"))),
        ),
        (
            "source-file \"/c d.toml\"",
            Binding::SourceFile(Some(path("/c d.toml"))),
        ),
        ("  detach-client  ", Detach),
    ];
    for (line, binding) in table {
        assert_eq!(parse_command(line), Ok(binding), "{line:?}");
    }
}

#[test]
fn errors_read_like_tmux() {
    let message = |line: &str| parse_command(line).unwrap_err().to_string();
    assert_eq!(message("split-windw"), "unknown command: split-windw");
    assert_eq!(
        message("split-window -x"),
        "unknown flag -x for split-window"
    );
    let bad = |command, argument: &str| CommandLineError::BadArgument {
        command,
        argument: argument.to_owned(),
    };
    assert_eq!(
        parse_command("resize-pane -U 0"),
        Err(bad("resize-pane", "0"))
    );
    assert_eq!(
        parse_command("resize-pane -U 1001"),
        Err(bad("resize-pane", "1001"))
    );
    assert_eq!(
        parse_command("select-window -t"),
        Err(CommandLineError::MissingArgument {
            command: "select-window",
            flag: "-t"
        })
    );
    assert_eq!(
        parse_command("select-pane -t :.x"),
        Err(bad("select-pane", ":.x"))
    );
    assert_eq!(
        parse_command("source-file 'a"),
        Err(CommandLineError::UnterminatedQuote)
    );
    assert_eq!(parse_command(""), Err(CommandLineError::Empty));
    assert_eq!(parse_command("   "), Err(CommandLineError::Empty));
    assert!(matches!(
        parse_command("split-window -h -v"),
        Err(CommandLineError::BadArgument {
            command: "split-window",
            ..
        })
    ));
    assert!(matches!(
        parse_command("resize-pane -U -D"),
        Err(CommandLineError::BadArgument { .. })
    ));
    assert!(matches!(
        parse_command("next-window extra"),
        Err(CommandLineError::BadArgument { .. })
    ));
}

#[test]
fn tokenizer_groups_quoted_words() {
    assert_eq!(
        tokenize("a  'b c' \"d e\" f'g h'i"),
        Ok(vec!["a".into(), "b c".into(), "d e".into(), "fg hi".into()])
    );
    assert_eq!(tokenize("'' x"), Ok(vec![String::new(), "x".into()]));
}

#[test]
fn aliases_parse_as_their_command() {
    let pairs = [
        ("splitw", "split-window"),
        ("splitw -h", "split-window -h"),
        ("neww", "new-window"),
        ("selectw -t 3", "select-window -t 3"),
        ("selectp -U", "select-pane -U"),
        ("resizep -D 5", "resize-pane -D 5"),
        ("source /a.toml", "source-file /a.toml"),
        ("display hello", "display-message hello"),
        ("killp", "kill-pane"),
        ("breakp", "break-pane"),
        ("breakp -d", "break-pane -d"),
        ("last", "last-window"),
        ("lastp", "last-pane"),
        ("next", "next-window"),
        ("prev", "previous-window"),
        ("detach", "detach-client"),
    ];
    for (alias, full) in pairs {
        assert!(parse_command(full).is_ok(), "{full:?}");
        assert_eq!(parse_command(alias), parse_command(full), "{alias:?}");
    }
}

#[test]
fn send_keys_parses_names_and_text() {
    let key = |name: &str| SendKey::Key(name.parse().expect("a valid key name"));
    let text = |text: &str| SendKey::Text(text.to_owned());
    let table = [
        ("send-keys C-w s", vec![key("C-w"), key("s")]),
        ("send C-w", vec![key("C-w")]),
        ("send-keys -l C-h", vec![text("C-h")]),
        ("send-keys hello", vec![text("hello")]),
        (
            "send-keys Up 'two words'",
            vec![key("Up"), text("two words")],
        ),
    ];
    for (line, keys) in table {
        assert_eq!(parse_command(line), Ok(Binding::SendKeys(keys)), "{line:?}");
    }
    assert_eq!(
        parse_command("display-message"),
        Err(CommandLineError::MissingArgument {
            command: "display-message",
            flag: "TEXT"
        })
    );
    assert_eq!(
        parse_command("send-keys"),
        Err(CommandLineError::MissingArgument {
            command: "send-keys",
            flag: "KEY"
        })
    );
}

#[test]
fn double_dash_ends_the_flags() {
    let text = |text: &str| SendKey::Text(text.to_owned());
    assert_eq!(
        parse_command("send-keys -l -- -n"),
        Ok(Binding::SendKeys(vec![text("-n")]))
    );
    assert_eq!(
        parse_command("send-keys -- -- Up"),
        Ok(Binding::SendKeys(vec![
            text("--"),
            SendKey::Key("Up".parse().expect("a valid key name"))
        ]))
    );
    assert_eq!(
        parse_command("display-message -- -n"),
        Ok(Binding::DisplayMessage("-n".to_owned()))
    );
    assert_eq!(
        parse_command("send-keys -n"),
        Err(CommandLineError::UnknownFlag {
            command: "send-keys",
            flag: "-n".to_owned()
        })
    );
}

fn pattern(source: &str) -> PanePattern {
    PanePattern::new(source).expect("a valid pattern")
}

#[test]
fn if_pane_command_parses_nested_branches() {
    let line = r#"if-pane-command '^vim$' 'send-keys C-h' 'if-pane-command fzf "select-pane -L" "select-pane -R"'"#;
    let left = Binding::SelectPane(PaneTarget::Towards(Direction::Left));
    let right = Binding::SelectPane(PaneTarget::Towards(Direction::Right));
    let key = SendKey::Key("C-h".parse().expect("a valid key name"));
    assert_eq!(
        parse_command(line),
        Ok(Binding::IfPaneCommand {
            pattern: pattern("^vim$"),
            then: Box::new(Binding::SendKeys(vec![key])),
            otherwise: Some(Box::new(Binding::IfPaneCommand {
                pattern: pattern("fzf"),
                then: Box::new(left.clone()),
                otherwise: Some(Box::new(right)),
            })),
        })
    );
    assert_eq!(
        parse_command("if-pane-command vim 'select-pane -L'"),
        Ok(Binding::IfPaneCommand {
            pattern: pattern("vim"),
            then: Box::new(left),
            otherwise: None,
        })
    );
}

#[test]
fn if_pane_command_bad_regex_is_error_naming_it() {
    let err = parse_command("if-pane-command '(vim' 'select-pane -L'").unwrap_err();
    assert!(
        matches!(&err, CommandLineError::BadPattern { pattern, .. } if pattern == "(vim"),
        "{err:?}"
    );
    assert!(err.to_string().contains("\"(vim\""), "{err}");
}

#[test]
fn if_pane_command_bad_branch_is_error() {
    let err = parse_command("if-pane-command vim 'select-pane -L' 'no-such-command'").unwrap_err();
    assert_eq!(
        err,
        CommandLineError::BadBranch {
            branch: "no-such-command".into(),
            reason: Box::new(CommandLineError::UnknownCommand("no-such-command".into())),
        }
    );
    assert!(err.to_string().contains("unknown command: no-such-command"));
    assert_eq!(
        parse_command("if-pane-command vim"),
        Err(CommandLineError::MissingArgument {
            command: "if-pane-command",
            flag: "THEN"
        })
    );
}
