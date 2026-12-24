use std::time::Duration;

use flummux_config::{Config, Origin, Table};

use super::*;
use crate::command::{DisplayText, LayoutChoice, LineBound, MessageOverrides, Preset};
use crate::floating::tree::Collapsed;
use crate::floating::tree::preview::Preview;
use crate::format::{Format, Scope};
use crate::model::{ClientId, PaneId, SessionId, WindowId};

/// The requester the command tests use.
const ATTACHED: Requester = Requester::Attached(ClientId(9));

/// `name` as a key.
fn k(name: &str) -> Key {
    name.parse().expect("a valid key name")
}

/// A `[bindings]` entry from the user's file; `None` unbinds the key.
fn user(key: &str, command: Option<&str>) -> BindingSpec {
    BindingSpec {
        table: Table::Prefix,
        key: key.into(),
        command: command.map(Into::into),
        repeat: false,
        origin: Origin::Binding { key: key.into() },
    }
}

/// The default bindings with `extra` applied over them, under `prefix`.
fn build(prefix: &str, extra: Vec<BindingSpec>) -> Result<KeyTable, SettingsError> {
    build_with(prefix, "none", extra)
}

fn with(extra: Vec<BindingSpec>) -> KeyTable {
    build("C-b", extra).expect("valid specs")
}

fn bound(keys: &KeyTable, name: &str) -> Option<Binding> {
    keys.get(TableId::PREFIX, &k(name))
        .map(|b| b.binding.clone())
}

#[test]
fn defaults_match_m2() {
    let keys = KeyTable::defaults();
    let check = |name: &str, binding: Binding| {
        assert_eq!(bound(&keys, name), Some(binding), "{name:?}");
    };
    check("\"", Binding::SplitPane(Axis::TopBottom));
    check("%", Binding::SplitPane(Axis::LeftRight));
    check("c", Binding::NewWindow);
    check("n", Binding::SelectWindow(WindowTarget::Next));
    check("p", Binding::SelectWindow(WindowTarget::Previous));
    check("l", Binding::SelectWindow(WindowTarget::Last));
    check("o", Binding::SelectPane(PaneTarget::Next));
    check(";", Binding::SelectPane(PaneTarget::Last));
    check("z", Binding::ZoomPane);
    check("d", Binding::Detach);
    check(
        ",",
        Binding::RenameWindow {
            target: None,
            name: None,
        },
    );
    check(
        "$",
        Binding::RenameSession {
            target: None,
            name: None,
        },
    );
    check("q", Binding::DisplayPanes);
    check("C-b", Binding::SendPrefix { second: false });
    check(
        "]",
        Binding::Buffer(BufferBinding::Paste {
            name: None,
            delete: false,
            bracket: true,
            separator: None,
            target: None,
        }),
    );
    check("-", Binding::Buffer(BufferBinding::Delete(None)));
    for (digit, n) in ('0'..='9').zip(0u32..) {
        check(
            &digit.to_string(),
            Binding::SelectWindowAt(WindowRef::In {
                session: None,
                index: Some(n),
            }),
        );
    }
    let directions = [
        ("Up", Direction::Up),
        ("Down", Direction::Down),
        ("Left", Direction::Left),
        ("Right", Direction::Right),
    ];
    for (name, dir) in directions {
        check(name, Binding::SelectPane(PaneTarget::Towards(dir)));
        check(&format!("C-{name}"), Binding::ResizePane(dir, 1));
        check(&format!("M-{name}"), Binding::ResizePane(dir, 5));
    }
    assert_eq!(keys.len(), 54, "no bindings beyond the defaults");
    for (key, bound) in keys.table(TableId::PREFIX) {
        let resizes = matches!(bound.binding, Binding::ResizePane(..));
        assert_eq!(bound.repeat, resizes, "{key:?}");
    }
    assert_eq!(keys.repeat_time, Duration::from_millis(500));
    assert_eq!(keys.escape_time(), Duration::from_millis(10));
}

#[test]
fn defaults_open_trees_and_copy_mode() {
    let keys = KeyTable::defaults();
    for (key, collapsed) in [("s", Collapsed::Sessions), ("w", Collapsed::Windows)] {
        let tree = bound(&keys, key);
        assert!(
            matches!(&tree, Some(Binding::ChooseTree(options)) if options.collapsed() == collapsed),
            "{key}: {tree:?}"
        );
    }
    for (key, page_up) in [("[", false), ("PPage", true)] {
        let enter = Binding::Copy(CopyBinding::Enter {
            target: None,
            page_up,
            exit_at_bottom: false,
        });
        assert_eq!(bound(&keys, key), Some(enter), "{key:?}");
    }
}

#[test]
fn defaults_arrange_panes_with_tmuxs_keys() {
    let keys = KeyTable::defaults();
    let check = |name: &str, arranged: Arrange| {
        assert_eq!(
            bound(&keys, name),
            Some(Binding::Arrange(arranged)),
            "{name:?}"
        );
    };
    check(
        "Space",
        Arrange::Layout {
            target: None,
            choice: LayoutChoice::Next,
        },
    );
    check(
        "M-5",
        Arrange::Layout {
            target: None,
            choice: LayoutChoice::Preset(Preset::Tiled),
        },
    );
    check(
        "{",
        Arrange::Swap {
            target: None,
            source: SwapSource::Previous,
            focus: true,
        },
    );
    check(
        "C-o",
        Arrange::Rotate {
            target: None,
            down: false,
        },
    );
}

#[test]
fn deferred_keys_are_unbound() {
    let keys = KeyTable::defaults();
    for name in ["x", "&", ":", "?", "!", "#", "="] {
        assert_eq!(bound(&keys, name), None, "{name:?}");
    }
}

#[test]
fn user_spec_overrides_default_key() {
    let keys = with(vec![user("c", Some("split-window -h"))]);
    assert_eq!(bound(&keys, "c"), Some(Binding::SplitPane(Axis::LeftRight)));
}

#[test]
fn unbind_removes() {
    let keys = with(vec![user("z", None)]);
    assert_eq!(bound(&keys, "z"), None);
    assert_eq!(keys.len(), 53);
}

fn assert_conflict(first: BindingSpec, second: BindingSpec) {
    let (at, earlier) = (second.origin.to_string(), first.origin.to_string());
    let err = build("C-b", vec![first, second]).expect_err("a conflict");
    assert_eq!(err.at, at);
    assert!(err.message.contains(&earlier), "{err}");
}

#[test]
fn alias_spellings_conflict() {
    let action = BindingSpec {
        table: Table::Prefix,
        key: "C-i".into(),
        command: Some("next-window".into()),
        repeat: false,
        origin: Origin::Action {
            action: "next-window".into(),
            variant: None,
        },
    };
    let err = build("C-b", vec![action, user("Tab", Some("last-window"))]).expect_err("conflict");
    assert_eq!(err.at, "[bindings] \"Tab\"");
    assert!(err.message.contains("[actions] next-window"), "{err}");
}

#[test]
fn escape_is_bindable_and_c_bracket_is_the_same_key() {
    let keys = build("C-b", vec![user("Escape", Some("last-window"))]).expect("bindable");
    assert_eq!(
        bound(&keys, "C-["),
        Some(Binding::SelectWindow(WindowTarget::Last))
    );
    let (escape, ctrl_bracket) = (k("Escape"), k("C-["));
    assert_eq!(escape, ctrl_bracket);
    assert_conflict(
        user("Escape", Some("last-window")),
        user("C-[", Some("next-window")),
    );
}

#[test]
fn a_user_unbind_conflicts_with_a_user_binding() {
    assert_conflict(user("x", Some("last-window")), user("x", None));
    assert_conflict(user("x", None), user("x", Some("last-window")));
}

#[test]
fn bad_key_and_command_name_their_origin() {
    let at = user("Nope", None).origin.to_string();
    let err = build("C-b", vec![user("Nope", Some("last-window"))]).expect_err("bad key");
    assert_eq!(err.at, at);
    assert!(err.message.contains("Nope"), "{err}");
    let at = user("q", None).origin.to_string();
    let err = build("C-b", vec![user("q", Some("split-windw"))]).expect_err("bad command");
    assert_eq!(err.at, at);
    assert_eq!(err.message, "unknown command: split-windw");
}

#[test]
fn a_bad_escape_in_a_binding_names_the_binding() {
    let at = user("x", None).origin.to_string();
    let err = build("C-b", vec![user("x", Some(r"send-keys \4"))]).expect_err("bad escape");
    assert_eq!(err.at, at);
    assert_eq!(err.message, r"invalid escape \4");
    let err = build("C-b", vec![user("x", Some("send-keys a;b"))]).expect_err("reserved ;");
    assert_eq!(err.at, at);
    assert_eq!(
        err.message,
        r"command sequences (;) are not supported yet; write \; for a semicolon"
    );
}

#[test]
fn prefix_must_be_one_byte() {
    let specs = Config::default().bindings().expect("the defaults flatten");
    for (prefix, prefix2, at) in [
        ("C-Up", "none", "[options] prefix"),
        ("none", "none", "[options] prefix"),
        ("C-b", "C-Up", "[options] prefix2"),
        ("C-b", "Nope", "[options] prefix2"),
    ] {
        let err = KeyTable::from_specs(
            prefix,
            prefix2,
            500,
            10,
            &[],
            &specs,
            &mut Reading::default(),
        )
        .expect_err("bad prefix");
        assert_eq!(err.at, at, "{prefix} {prefix2}");
    }
    assert!(
        KeyTable::from_specs("C-b", "none", 500, 10, &[], &specs, &mut Reading::default()).is_ok()
    );
    let keys = KeyTable::from_specs("`", "C-a", 500, 10, &[], &specs, &mut Reading::default())
        .expect("a backtick is a prefix");
    assert!(keys.is_prefix(b'`') && keys.is_prefix(0x01) && !keys.is_prefix(0x02));
}

#[test]
fn prefix_none_is_refused_and_prefix2_none_is_no_second_prefix() {
    let specs = Config::default().bindings().expect("the defaults flatten");
    let err = KeyTable::from_specs(
        "none",
        "none",
        500,
        10,
        &[],
        &specs,
        &mut Reading::default(),
    )
    .expect_err("no prefix");
    assert_eq!(err.at, "[options] prefix");
    assert_eq!(err.message, "a prefix key is required");
    let keys = KeyTable::from_specs("C-a", "none", 500, 10, &[], &specs, &mut Reading::default())
        .expect("one prefix");
    assert_eq!(keys.prefix(), 0x01);
    assert_eq!(keys.prefix2(), None);
    assert!(keys.is_prefix(0x01) && !keys.is_prefix(0x00));
}

#[test]
fn prefix_key_can_be_rebound() {
    let keys = build("C-a", vec![user("C-a", Some("last-window"))]).expect("valid");
    assert_eq!(
        bound(&keys, "C-a"),
        Some(Binding::SelectWindow(WindowTarget::Last))
    );
    assert!(keys.is_prefix(0x01));
}

/// The commands the session and window bindings stand for, with and
/// without a target, looking at `session` and `window`.
fn kills_and_renames(session: SessionId, window: WindowId) -> Vec<(Binding, Command)> {
    let mut table = Vec::new();
    for aimed in [false, true] {
        let name = String::from("n");
        let (target_session, target_window) = (
            aimed.then_some(SessionRef::Id(SessionId(99))),
            aimed.then_some(WindowRef::Id(WindowId(99))),
        );
        table.extend([
            (
                Binding::KillSession(target_session.clone()),
                Command::KillSession { session },
            ),
            (
                Binding::KillWindow(target_window.clone()),
                Command::KillWindow { window },
            ),
            (
                Binding::RenameSession {
                    target: target_session,
                    name: Some(name.clone()),
                },
                Command::RenameSession {
                    session,
                    name: name.clone(),
                },
            ),
            (
                Binding::RenameWindow {
                    target: target_window,
                    name: Some(name.clone()),
                },
                Command::RenameWindow { window, name },
            ),
        ]);
    }
    table
}

/// A message with its own way of being shown, and the command it stands for
/// when the client is `ClientId(9)` and looking at `pane`.
fn message(pane: PaneId) -> (Binding, Command) {
    let format = Format::parse("#S", Scope::Pane, "display-message").unwrap();
    let overrides = MessageOverrides {
        lasts: Some(None),
        ..MessageOverrides::default()
    };
    let binding = Binding::DisplayMessage {
        target: None,
        message: format.clone(),
        print: false,
        overrides,
    };
    let command = Command::DisplayMessage {
        client: ClientId(9),
        text: DisplayText::format(format, pane),
        overrides,
    };
    (binding, command)
}

/// The commands every binding stands for when the client is `ClientId(9)`
/// and looking at session `s`, window `w` and pane `p`.
fn expected(s: u32, w: u32, p: u32) -> Vec<(Binding, Command)> {
    let (session, window, pane) = (SessionId(s), WindowId(w), PaneId(p));
    let open = |axis| Command::SplitPane {
        pane,
        axis,
        command: None,
        cwd: None,
        focus: true,
    };
    let mut table = vec![
        (
            Binding::Detach,
            Command::DetachClient {
                client: ClientId(9),
                from: None,
            },
        ),
        (Binding::SplitPane(Axis::TopBottom), open(Axis::TopBottom)),
        (
            Binding::NewWindow,
            Command::NewWindow {
                session,
                command: None,
                cwd: None,
                focus: true,
            },
        ),
        (
            Binding::SelectWindow(WindowTarget::Last),
            Command::SelectWindow {
                session,
                target: WindowTarget::Last,
            },
        ),
        (
            Binding::SelectWindowAt(WindowRef::Id(WindowId(99))),
            Command::SelectWindow {
                session,
                target: WindowTarget::Id(window),
            },
        ),
        (
            Binding::SelectPane(PaneTarget::Next),
            Command::SelectPane {
                window,
                origin: Some(pane),
                target: PaneTarget::Next,
            },
        ),
        (
            Binding::ResizePane(Direction::Left, 5),
            Command::ResizePane {
                pane,
                direction: Direction::Left,
                cells: 5,
            },
        ),
        (Binding::ZoomPane, Command::ZoomPane { window }),
        (Binding::KillPane(None), Command::KillPane { pane }),
        (
            Binding::KillPane(Some(PaneRef::Id(PaneId(99)))),
            Command::KillPane { pane },
        ),
        (
            Binding::BreakPane { focus: false },
            Command::BreakPane { pane, focus: false },
        ),
        (Binding::KillServer, Command::KillServer),
    ];
    table.push(message(pane));
    table.extend(kills_and_renames(session, window));
    table
}

#[test]
fn command_for_targets_the_focus() {
    for (s, w, p) in [(1, 2, 3), (4, 5, 6)] {
        let focus = Focus {
            session: SessionId(s),
            window: WindowId(w),
            pane: PaneId(p),
        };
        for (binding, command) in expected(s, w, p) {
            assert_eq!(command_for(&binding, ATTACHED, focus), Some(command));
        }
    }
}

#[test]
fn bindings_the_key_handler_owns_have_no_command() {
    let focus = Focus {
        session: SessionId(1),
        window: WindowId(2),
        pane: PaneId(3),
    };
    assert_eq!(
        command_for(&Binding::SendPrefix { second: false }, ATTACHED, focus),
        None
    );
}

#[test]
fn list_buffers_cannot_be_bound() {
    let err = build("C-b", vec![user("b", Some("list-buffers"))]).expect_err("a read");
    assert_eq!(
        err.message,
        "list-buffers prints to the command line, so it cannot be bound to a key"
    );
}

#[test]
fn buffer_bindings_stand_for_buffer_commands() {
    let focus = Focus {
        session: SessionId(1),
        window: WindowId(2),
        pane: PaneId(3),
    };
    let set = |clipboard| {
        Binding::Buffer(BufferBinding::Set {
            name: Some("n".into()),
            text: "x".into(),
            append: true,
            clipboard,
        })
    };
    let sets = |clipboard| Command::SetBuffer {
        name: Some("n".into()),
        text: "x".into(),
        append: true,
        clipboard,
        shown: None,
        pin: None,
    };
    let paste = |separator: Option<&str>| {
        Binding::Buffer(BufferBinding::Paste {
            name: Some("n".into()),
            delete: true,
            bracket: true,
            separator: separator.map(str::to_owned),
            target: Some(PaneRef::Id(PaneId(99))),
        })
    };
    let pastes = |separator: &str| Command::PasteBuffer {
        pane: PaneId(3),
        name: Some("n".into()),
        delete: true,
        bracket: true,
        separator: separator.to_owned(),
        shown: None,
        pin: None,
    };
    let cli = Requester::Cli(ClientId(9));
    let cases = [
        (set(true), ATTACHED, sets(Some(ClientId(9)))),
        (set(true), cli, sets(None)),
        (set(false), ATTACHED, sets(None)),
        (
            Binding::Buffer(BufferBinding::Rename {
                name: None,
                new_name: "m".into(),
            }),
            cli,
            Command::RenameBuffer {
                name: None,
                new_name: "m".into(),
                pin: None,
            },
        ),
        (
            Binding::Buffer(BufferBinding::Delete(Some("n".into()))),
            ATTACHED,
            Command::DeleteBuffer {
                name: Some("n".into()),
                pin: None,
            },
        ),
        (
            Binding::Buffer(BufferBinding::List),
            cli,
            Command::ListBuffers,
        ),
        (paste(None), ATTACHED, pastes("\r")),
        (paste(Some(", ")), cli, pastes(", ")),
    ];
    for (binding, requester, command) in cases {
        let built = command_for(&binding, requester, focus);
        assert_eq!(built, Some(command), "{binding:?}");
    }
}

#[test]
fn a_rename_without_a_name_asks_where_it_is_aimed_and_has_no_command() {
    let focus = Focus {
        session: SessionId(1),
        window: WindowId(2),
        pane: PaneId(3),
    };
    let session = Binding::RenameSession {
        target: None,
        name: None,
    };
    let window = Binding::RenameWindow {
        target: None,
        name: None,
    };
    let named = Binding::RenameWindow {
        target: None,
        name: Some("n".into()),
    };
    assert_eq!(
        rename_prompt(&session, focus),
        Some(Renaming::Session(SessionId(1)))
    );
    assert_eq!(
        rename_prompt(&window, focus),
        Some(Renaming::Window(WindowId(2)))
    );
    assert_eq!(rename_prompt(&named, focus), None);
    assert_eq!(rename_prompt(&Binding::ZoomPane, focus), None);
    assert_eq!(command_for(&session, ATTACHED, focus), None);
    assert_eq!(command_for(&window, ATTACHED, focus), None);
}

#[test]
fn source_file_binding_runs_source_file() {
    let focus = Focus {
        session: SessionId(1),
        window: WindowId(2),
        pane: PaneId(3),
    };
    for path in [None, Some(PathBuf::from("/x.toml"))] {
        let binding = Binding::SourceFile(path.clone());
        let expected = Command::SourceFile {
            path,
            requester: Some(ATTACHED),
        };
        assert_eq!(command_for(&binding, ATTACHED, focus), Some(expected));
    }
}

#[test]
fn respawn_pane_can_be_bound() {
    let keys = with(vec![user("R", Some("respawn-pane -k"))]);
    assert_eq!(
        bound(&keys, "R"),
        Some(Binding::RespawnPane {
            target: None,
            kill: true,
            cwd: None,
            words: Vec::new(),
        })
    );
}

#[test]
fn source_file_binding_needs_an_absolute_path() {
    let err = build("C-b", vec![user("r", Some("source-file x.toml"))]).expect_err("relative");
    assert_eq!(err.at, "[bindings] \"r\"");
    assert_eq!(err.message, "source-file needs an absolute path: x.toml");
    for ok in [
        "source-file",
        "source-file /etc/f.toml",
        "source-file ~/f.toml",
    ] {
        build("C-b", vec![user("r", Some(ok))]).expect(ok);
    }
}

#[test]
fn branches_of_if_pane_command_get_the_same_checks() {
    let relative = "if-pane-command x 'source-file rel.toml'";
    let err = build("C-b", vec![user("r", Some(relative))]).expect_err("relative");
    assert_eq!(err.message, "source-file needs an absolute path: rel.toml");
    let second = "if-pane-command x 'send-keys a' 'send-prefix -2'";
    let err = build("C-b", vec![user("C-w", Some(second))]).expect_err("no prefix2");
    assert_eq!(err.message, "send-prefix -2 needs prefix2");
}

#[test]
fn a_choose_tree_template_gets_the_checks_of_a_binding() {
    let cases = [
        (
            "choose-tree 'switch-client -T nosuch'",
            "can't find key table: nosuch",
        ),
        (
            "choose-tree 'source-file x.toml'",
            "source-file needs an absolute path: x.toml",
        ),
        (
            "choose-tree 'source-file %%'",
            "source-file needs an absolute path: $0",
        ),
        (
            "if-pane-command x 'send-keys a' \"choose-tree 'switch-client -T nosuch'\"",
            "can't find key table: nosuch",
        ),
    ];
    for (line, message) in cases {
        let err = keys_of(&format!("[bindings]\nt = {line:?}\n")).expect_err(line);
        assert_eq!(err.at, "[bindings] \"t\"", "{line}");
        assert_eq!(err.message, message, "{line}");
    }
    let prefix2 = "choose-tree 'send-prefix -2'";
    let err = build("C-b", vec![user("t", Some(prefix2))]).expect_err("no prefix2");
    assert_eq!(err.message, "send-prefix -2 needs prefix2");
    keys_of("[bindings]\nt = \"choose-tree 'switch-client -T e'\"\n[key-tables.e]\n")
        .expect("a declared table");
    keys_of("[bindings]\nt = \"choose-tree 'source-file ~/x.toml'\"\n").expect("a home path");
}

/// `prefix` and `prefix2` with the default bindings and `extra` over them.
fn build_with(
    prefix: &str,
    prefix2: &str,
    extra: Vec<BindingSpec>,
) -> Result<KeyTable, SettingsError> {
    let mut config = Config::default();
    config.options.prefix = prefix.into();
    let mut specs = config.bindings().expect("the defaults flatten");
    specs.extend(extra);
    KeyTable::from_specs(
        prefix,
        prefix2,
        500,
        10,
        &[],
        &specs,
        &mut Reading::default(),
    )
}

#[test]
fn prefix_equal_to_default_key_goes_to_send_prefix() {
    let keys = build("n", vec![]).expect("valid");
    assert_eq!(
        bound(&keys, "n"),
        Some(Binding::SendPrefix { second: false })
    );
    assert_eq!(
        keys.warnings(),
        [
            r#"prefix "n" is also the default key of [actions.select-window] next, so pressing it twice sends the prefix; set [actions.select-window] next to keep it"#
        ]
    );
}

#[test]
fn prefix_c_warns_new_window() {
    let keys = build("c", vec![]).expect("valid");
    assert_eq!(
        bound(&keys, "c"),
        Some(Binding::SendPrefix { second: false })
    );
    assert_eq!(
        keys.warnings(),
        [
            r#"prefix "c" is also the default key of [actions] new-window, so pressing it twice sends the prefix; set [actions] new-window to keep it"#
        ]
    );
}

#[test]
fn prefix_bracket_warns_copy_mode() {
    let keys = build("[", vec![]).expect("valid");
    assert_eq!(
        bound(&keys, "["),
        Some(Binding::SendPrefix { second: false })
    );
    assert_eq!(
        keys.warnings(),
        [
            r#"prefix "[" is also the default key of [actions] copy-mode, so pressing it twice sends the prefix; set [actions] copy-mode to keep it"#
        ]
    );
}

#[test]
fn user_binding_beats_send_prefix_default() {
    let config =
        flummux_config::parse("[options]\nprefix = \"n\"\n[actions.select-window]\nnext = \"n\"\n")
            .expect("parses");
    let specs = config.bindings().expect("flattens");
    let keys = KeyTable::from_specs("n", "none", 500, 10, &[], &specs, &mut Reading::default())
        .expect("valid");
    assert_eq!(
        bound(&keys, "n"),
        Some(Binding::SelectWindow(WindowTarget::Next))
    );
    assert_eq!(keys.warnings(), &[] as &[String]);
}

#[test]
fn a_later_user_key_retracts_the_clash_warning() {
    for command in [Some("next-window"), None] {
        let keys = build("n", vec![user("n", command)]).expect("valid");
        assert_eq!(keys.warnings(), &[] as &[String], "{command:?}");
    }
}

#[test]
fn default_prefix_has_no_warnings() {
    assert_eq!(KeyTable::defaults().warnings(), &[] as &[String]);
}

#[test]
fn send_prefix_2_sends_prefix2() {
    let keys = build_with("C-b", "C-w", vec![user("C-w", Some("send-prefix -2"))]).expect("valid");
    assert_eq!(
        bound(&keys, "C-w"),
        Some(Binding::SendPrefix { second: true })
    );
    assert_eq!(keys.prefix2(), Some(0x17));
    assert_eq!(keys.prefix(), 0x02);
}

#[test]
fn send_prefix_2_without_prefix2_is_an_error() {
    let err = build("C-b", vec![user("C-w", Some("send-prefix -2"))]).expect_err("no prefix2");
    assert_eq!(err.at, "[bindings] \"C-w\"");
    assert_eq!(err.message, "send-prefix -2 needs prefix2");
}

/// A `[root-bindings]` entry from the user's file.
fn root(key: &str, command: Option<&str>) -> BindingSpec {
    BindingSpec {
        table: Table::Root,
        origin: Origin::RootBinding { key: key.into() },
        ..user(key, command)
    }
}

#[test]
fn root_and_prefix_tables_are_separate() {
    let keys = with(vec![
        root("C-\\", Some("select-pane -l")),
        root("z", Some("resize-pane -Z")),
    ]);
    assert_eq!(
        keys.get(TableId::ROOT, &k("C-\\"))
            .map(|b| b.binding.clone()),
        Some(Binding::SelectPane(PaneTarget::Last))
    );
    assert!(keys.get(TableId::PREFIX, &k("C-\\")).is_none());
    assert!(keys.get(TableId::PREFIX, &k("z")).is_some());
    assert!(keys.decodes_all());
    assert!(!with(vec![]).decodes_all());
}

#[test]
fn same_key_in_both_tables_is_not_a_clash() {
    let keys = with(vec![
        user("C-\\", Some("select-pane -l")),
        root("C-\\", Some("select-pane -l")),
    ]);
    assert!(
        keys.get(TableId::PREFIX, &k("C-\\")).is_some()
            && keys.get(TableId::ROOT, &k("C-\\")).is_some()
    );
}

#[test]
fn a_key_twice_in_the_root_table_is_a_conflict() {
    let err = build(
        "C-b",
        vec![root("M-h", Some("select-pane -L")), root("M-h", None)],
    )
    .expect_err("two writes");
    assert_eq!(err.at, "[root-bindings] \"M-h\"");
}

#[test]
fn root_none_unbinds_and_errors_name_the_table() {
    assert!(!with(vec![root("a", None)]).decodes_all());
    let err = build("C-b", vec![root("M-h", Some("frobnicate"))]).expect_err("bad command");
    assert_eq!(err.at, "[root-bindings] \"M-h\"");
}

#[test]
fn a_bound_message_that_is_not_a_format_is_a_config_error() {
    let err = build("C-b", vec![user("m", Some("display-message 'PR #29'"))]);
    let err = err.expect_err("a lone # is refused");
    assert_eq!(err.at, "[bindings] \"m\"");
    assert_eq!(err.message, "unknown format sequence #2: write ## for a #");
    assert!(build("C-b", vec![user("m", Some("display-message 'PR ##29'"))]).is_ok());
}

#[test]
fn a_read_cannot_be_bound_to_a_key() {
    let refused = |table: BindingSpec| build("C-b", vec![table]).expect_err("a read");
    let reads = [
        ("list-sessions", "list-sessions"),
        ("lsw -a", "list-windows"),
        ("list-panes -s", "list-panes"),
        ("has-session -t x", "has-session"),
        ("capture-pane -p", "capture-pane"),
        ("display-message -p '#S'", "display-message -p"),
    ];
    for (line, name) in reads {
        let message = format!("{name} prints to the command line, so it cannot be bound to a key");
        let err = refused(user("l", Some(line)));
        assert_eq!(err.at, "[bindings] \"l\"", "{line:?}");
        assert_eq!(err.message, message, "{line:?}");
        let err = refused(root("M-l", Some(line)));
        assert_eq!(err.message, message, "{line:?}");
    }
    let then = refused(user("l", Some("if-pane-command vim 'capture-pane -p'")));
    assert_eq!(
        then.message,
        "capture-pane prints to the command line, so it cannot be bound to a key"
    );
    let then = refused(user(
        "l",
        Some("if-pane-command vim 'display -p x' 'display x'"),
    ));
    assert_eq!(
        then.message,
        "display-message -p prints to the command line, so it cannot be bound to a key"
    );
    let otherwise = "if-pane-command vim 'send-keys x' 'list-panes'";
    let err = refused(user("l", Some(otherwise)));
    assert_eq!(
        err.message,
        "list-panes prints to the command line, so it cannot be bound to a key"
    );
}

#[test]
fn reads_stand_for_their_commands() {
    let focus = Focus {
        session: SessionId(1),
        window: WindowId(2),
        pane: PaneId(3),
    };
    let lists = |all: bool, session: bool| Binding::ListPanes {
        all,
        session,
        target: None,
        format: None,
    };
    let windows = |all: bool| Binding::ListWindows {
        all,
        target: None,
        format: None,
    };
    let panes = |scope| Command::ListPanes {
        scope,
        fields: PaneFields::NONE,
    };
    let range = CaptureRange {
        start: LineBound::Edge,
        end: LineBound::At(-1),
    };
    let table = [
        (Binding::ListSessions(None), Command::ListSessions),
        (
            windows(true),
            Command::ListWindows {
                scope: WindowScope::All,
            },
        ),
        (
            windows(false),
            Command::ListWindows {
                scope: WindowScope::Session(focus.session),
            },
        ),
        (lists(true, false), panes(PaneScope::All)),
        (lists(false, true), panes(PaneScope::Session(focus.session))),
        (lists(false, false), panes(PaneScope::Window(focus.window))),
        (
            Binding::HasSession(Some(SessionRef::Name("x".into()))),
            Command::HasSession {
                session: focus.session,
            },
        ),
        (
            Binding::CapturePane {
                target: Some(PaneRef::Id(PaneId(99))),
                range,
                escapes: true,
            },
            Command::CapturePane {
                pane: focus.pane,
                range,
                escapes: true,
            },
        ),
    ];
    for (binding, command) in table {
        assert_eq!(
            command_for(&binding, ATTACHED, focus),
            Some(command),
            "{binding:?}"
        );
    }
}

#[test]
fn a_pane_listing_asks_for_the_costly_fields_its_format_shows() {
    let focus = Focus {
        session: SessionId(1),
        window: WindowId(2),
        pane: PaneId(3),
    };
    let fields = |text: &str| {
        let format = Format::parse(text, Scope::Pane, "list-panes").unwrap();
        let binding = Binding::ListPanes {
            all: false,
            session: false,
            target: None,
            format: Some(format),
        };
        match command_for(&binding, ATTACHED, focus) {
            Some(Command::ListPanes { fields, .. }) => fields,
            other => panic!("{text}: {other:?}"),
        }
    };
    let path = PaneFields {
        current_path: true,
        ..PaneFields::NONE
    };
    for (text, expected) in [
        ("#{pane_id} #{pane_pid}", PaneFields::NONE),
        ("#{pane_current_command}", PaneFields::CURRENT_COMMAND),
        ("#{pane_current_path}", path),
        (
            "#{pane_current_command}#{?pane_active,#{pane_current_path},}",
            PaneFields::ALL,
        ),
        ("#{E:@any}", PaneFields::ALL),
    ] {
        assert_eq!(fields(text), expected, "{text}");
    }
}

#[test]
fn only_a_listing_has_a_format() {
    let format = Format::parse("#{session_name}", Scope::Session, "list-sessions").unwrap();
    let listing = Binding::ListSessions(Some(format.clone()));
    assert_eq!(listing.format(), Some(&format));
    assert_eq!(listing.prints(), Some("list-sessions"));
    assert_eq!(Binding::ListSessions(None).format(), None);
    assert_eq!(Binding::HasSession(None).format(), None);
    assert_eq!(Binding::ZoomPane.format(), None);
    assert_eq!(Binding::ZoomPane.prints(), None);
    assert_eq!(display("#S").format(), None);
    assert_eq!(display("#S").prints(), None);
}

#[test]
fn a_printing_message_lists_its_pane() {
    let message = Format::parse("#{pane_current_command}", Scope::Pane, "x").unwrap();
    let printing = Binding::DisplayMessage {
        target: None,
        message: message.clone(),
        print: true,
        overrides: MessageOverrides::default(),
    };
    assert_eq!(printing.prints(), Some("display-message -p"));
    assert_eq!(printing.format(), Some(&message));
    let focus = Focus {
        session: SessionId(1),
        window: WindowId(2),
        pane: PaneId(3),
    };
    assert_eq!(
        command_for(&printing, Requester::Cli(ClientId(9)), focus),
        Some(Command::ListPanes {
            scope: PaneScope::Pane(PaneId(3)),
            fields: PaneFields::CURRENT_COMMAND,
        })
    );
}

/// The table `toml` declares, built as the server builds it.
fn keys_of(toml: &str) -> Result<KeyTable, SettingsError> {
    let config = flummux_config::parse(toml).expect("valid TOML");
    let specs = config.bindings().expect("the bindings flatten");
    let tables = config.key_tables().expect("valid table names");
    KeyTable::from_specs(
        &config.options.prefix,
        &config.options.prefix2,
        500,
        10,
        &tables,
        &specs,
        &mut Reading::default(),
    )
}

#[test]
fn named_table_keys_are_bound_in_their_table() {
    let keys = keys_of("[key-tables.t]\nh = \"new-window\"").expect("valid");
    let t = keys.table_named("t").expect("declared");
    assert_eq!(
        keys.get(t, &k("h")).map(|b| b.binding.clone()),
        Some(Binding::NewWindow)
    );
    assert!(keys.get(TableId::PREFIX, &k("h")).is_none());
    assert!(keys.get(TableId::ROOT, &k("h")).is_none());
    assert_eq!(keys.table_named("prefix"), Some(TableId::PREFIX));
    assert_eq!(keys.table_named("root"), Some(TableId::ROOT));
    assert_eq!(keys.table_named("u"), None);
}

#[test]
fn a_key_twice_in_one_named_table_is_an_error() {
    let err = keys_of("[key-tables.t]\n\"C-i\" = \"new-window\"\nTab = \"new-window\"")
        .expect_err("two spellings of one key");
    assert_eq!(err.at, "[key-tables.t] \"Tab\"");
    assert_eq!(
        err.message,
        "key \"Tab\" is already bound by [key-tables.t] \"C-i\""
    );
}

#[test]
fn the_same_key_in_two_tables_is_not_a_clash() {
    let toml = "[bindings]\nh = \"new-window\"\n[root-bindings]\nh = \"new-window\"\n[key-tables.a]\nh = \"new-window\"\n[key-tables.b]\nh = \"new-window\"";
    let keys = keys_of(toml).expect("four tables, one key each");
    for name in ["prefix", "root", "a", "b"] {
        let table = keys.table_named(name).expect("a table");
        assert!(keys.get(table, &k("h")).is_some(), "{name}");
    }
}

#[test]
fn named_table_command_lines_are_checked() {
    for (key, line) in [
        ("l", "list-panes"),
        ("x", "frobnicate"),
        ("s", "source-file rel.toml"),
        ("p", "send-prefix -2"),
    ] {
        let expected =
            build("C-b", vec![user(key, Some(line))]).expect_err("refused in [bindings]");
        let err = keys_of(&format!("[key-tables.t]\n{key} = {line:?}\n")).expect_err("refused");
        assert_eq!(err.at, format!("[key-tables.t] \"{key}\""), "{line:?}");
        assert_eq!(err.message, expected.message, "{line:?}");
    }
}

#[test]
fn a_spec_for_an_undeclared_table_is_refused() {
    let spec = BindingSpec {
        table: Table::Named("t".into()),
        key: "h".into(),
        command: Some("new-window".into()),
        repeat: false,
        origin: Origin::KeyTable {
            table: "t".into(),
            key: "h".into(),
        },
    };
    let err = KeyTable::from_specs(
        "C-b",
        "none",
        500,
        10,
        &[],
        &[spec],
        &mut Reading::default(),
    )
    .expect_err("undeclared");
    assert_eq!(err.at, "[key-tables.t] \"h\"");
    assert_eq!(err.message, "can't find key table: t");
}

#[test]
fn switch_client_parses_with_its_alias_and_needs_a_flag() {
    for line in ["switch-client -T t", "switchc -Tt"] {
        assert_eq!(
            parse::parse_command(line),
            Ok(Binding::SwitchClient("t".into())),
            "{line}"
        );
    }
    let message = |line: &str| parse::parse_command(line).unwrap_err().to_string();
    assert_eq!(message("switch-client"), "switch-client needs -t|-T");
    assert_eq!(
        message("switch-client -c x -T t"),
        "unknown flag -c for switch-client"
    );
}

#[test]
fn switch_client_t_names_a_session() {
    for (line, name) in [
        ("switch-client -t work", "work"),
        ("switchc -t=work", "=work"),
        ("switch-client -t '$1'", "$1"),
    ] {
        let binding = parse::parse_command(line).unwrap();
        assert_eq!(
            binding,
            Binding::SwitchSession(name.parse().unwrap()),
            "{line}"
        );
        assert!(matches!(binding.target(), Some(BindingTarget::Session(_))));
    }
    let message = |line: &str| parse::parse_command(line).unwrap_err().to_string();
    assert_eq!(
        message("switch-client -T root -t work"),
        "-t cannot be combined with -T for switch-client"
    );
    assert_eq!(message("switch-client -t ''"), "empty target");
}

#[test]
fn a_switch_to_an_undeclared_table_is_a_config_error() {
    for line in [
        "switch-client -T nope",
        "if-pane-command x 'send-keys a' 'switch-client -T nope'",
    ] {
        let err = keys_of(&format!("[bindings]\nr = {line:?}\n")).expect_err("undeclared");
        assert_eq!(err.at, "[bindings] \"r\"", "{line}");
        assert_eq!(err.message, "can't find key table: nope", "{line}");
    }
    for table in ["prefix", "root"] {
        keys_of(&format!("[bindings]\nr = \"switch-client -T {table}\"\n")).expect(table);
    }
    keys_of("[bindings]\nr = \"switch-client -T e\"\n[key-tables.e]\n").expect("empty, declared");
}

/// What `choose-tree` parses to: how it folds, its line format's text and
/// its template's text.
fn tree_parts(line: &str) -> (Collapsed, String, Option<String>) {
    let Ok(Binding::ChooseTree(options)) = parse::parse_command(line) else {
        panic!("{line} is not a choose-tree");
    };
    let template = options.template().map(|t| t.source().to_owned());
    (
        options.collapsed(),
        options.format().source().to_owned(),
        template,
    )
}

#[test]
fn choose_tree_parses_its_flags() {
    let (collapsed, format, template) = tree_parts("choose-tree -Zs");
    assert_eq!(collapsed, Collapsed::Sessions);
    assert_eq!(format, parse::DEFAULT_TREE_FORMAT);
    assert_eq!(template, None);
    assert_eq!(tree_parts("choose-tree").0, Collapsed::Nothing);
    assert_eq!(tree_parts("choose-tree -N -Zw").0, Collapsed::Windows);
    let line = "choose-tree -w -F '#{window_name}' 'kill-pane -t %%'";
    assert_eq!(
        tree_parts(line),
        (
            Collapsed::Windows,
            "#{window_name}".to_owned(),
            Some("kill-pane -t %%".to_owned())
        )
    );
}

#[test]
fn choose_tree_counts_its_n_flags() {
    let preview = |line: &str| match parse::parse_command(line) {
        Ok(Binding::ChooseTree(options)) => options.preview(),
        other => panic!("{line}: {other:?}"),
    };
    assert_eq!(preview("choose-tree"), Preview::Normal);
    assert_eq!(preview("choose-tree -N"), Preview::Off);
    for line in [
        "choose-tree -N -N",
        "choose-tree -NN",
        "choose-tree -ZNNs",
        "choose-tree -NNN",
    ] {
        assert_eq!(preview(line), Preview::Big, "{line}");
    }
}

#[test]
fn only_n_of_choose_tree_may_be_repeated() {
    for (line, message) in [
        ("choose-tree -Z -Z", "flag -Z given twice for choose-tree"),
        ("split-window -h -h", "flag -h given twice for split-window"),
    ] {
        assert_eq!(parse::parse_command(line).unwrap_err().to_string(), message);
    }
}

#[test]
fn choose_tree_refuses_s_with_w() {
    let err = parse::parse_command("choose-tree -w -s").unwrap_err();
    assert_eq!(
        err.to_string(),
        "-s cannot be combined with -w for choose-tree"
    );
}

#[test]
fn choose_tree_refuses_a_bad_format() {
    let err = parse::parse_command("choose-tree -F '#{nope}'").unwrap_err();
    assert_eq!(err.to_string(), "unknown format variable: nope");
}

#[test]
fn choose_tree_refuses_a_second_template() {
    let err = parse::parse_command("choose-tree 'kill-pane' 'kill-window'").unwrap_err();
    assert_eq!(
        err.to_string(),
        "invalid argument \"kill-window\" for choose-tree"
    );
    let err = parse::parse_command("choose-tree 'nope %%'").unwrap_err();
    assert!(err.to_string().starts_with("invalid template"), "{err}");
}

#[test]
fn choose_tree_prints_nothing_and_has_no_target() {
    let binding = parse::parse_command("choose-tree").unwrap();
    assert_eq!(binding.prints(), None);
    assert_eq!(binding.format(), None);
    assert!(binding.target().is_none());
}

#[test]
fn choose_tree_is_bindable() {
    let keys = keys_of("[bindings]\nb = \"choose-tree -s 'kill-pane -t %%'\"\n").unwrap();
    assert!(matches!(
        keys.get(TableId::PREFIX, &k("b")).map(|b| &b.binding),
        Some(Binding::ChooseTree(_))
    ));
    let focus = Focus {
        session: SessionId(1),
        window: WindowId(2),
        pane: PaneId(3),
    };
    let binding = parse::parse_command("choose-tree").unwrap();
    let command = command_for(&binding, ATTACHED, focus);
    assert!(matches!(
        command,
        Some(Command::ChooseTree {
            client: ClientId(9),
            ..
        })
    ));
}
