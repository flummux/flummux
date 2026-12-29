use super::super::harness::{Harness, P0, P2, P3};
use super::*;
use crate::bindings::{
    Arrange, BufferBinding, CopyBinding, HighlightBinding, LaunchBinding, PaneRef, PasteBinding,
    ReadBinding, ServerBinding, SessionRef, SetOptionBinding, WindowRef, parse_command,
};
use crate::command::{
    Axis, CaptureRange, Direction, DisplayText, MessageOverrides, PaneTarget, WindowTarget,
    tree_options,
};
use crate::copy::SearchDirection;
use crate::floating::{Renaming, Searching};
use crate::format::{Format, Scope};
use crate::model::{ClientId, SessionId, WindowId};

/// The requester the conversion's tests use.
const ATTACHED: Requester = Requester::Attached(ClientId(9));

/// Where the client looks in the tests that need only one place.
const FOCUS: Focus = Focus {
    session: SessionId(1),
    window: WindowId(2),
    pane: PaneId(3),
};

/// What `binding` does when `requester` runs it aimed at `focus`, with a
/// state that has no session.
fn action_at(binding: &Binding, requester: Requester, focus: Focus) -> BindingAction {
    let action = Harness::safe()
        .state
        .aimed_action(binding, requester, focus);
    action.unwrap()
}

/// Sessions `a` (`$0`: window index 0 holding `%0`, window index 1
/// holding `%1` and the active `%2`), `1` (`$1`, `%3`), `$0` (`$2`,
/// `%4`) and `%x` (`$3`, `%5`), with the focus on `a`'s window 0. Also
/// returns `a`'s window 1.
fn targets() -> (Harness, Focus, WindowId) {
    let mut h = Harness::safe();
    h.create(Some("a"));
    let (second, _) = h.new_window(0, false);
    h.split(1, Axis::LeftRight, true);
    for name in ["1", "$0", "%x"] {
        h.create(Some(name));
    }
    let current = Focus {
        session: SessionId(0),
        window: WindowId(0),
        pane: P0,
    };
    (h, current, second)
}

/// The pane `kill-pane -t text` aims at, or the error that parsing or
/// resolving `text` gives.
fn aimed(h: &Harness, current: Focus, text: &str) -> Result<PaneId, String> {
    let pane: PaneRef = text.parse().map_err(|e| format!("parse: {e}"))?;
    h.state
        .aim(&Binding::KillPane(Some(pane)), current)
        .map(|focus| focus.pane)
        .map_err(|e| e.to_string())
}

#[test]
fn targets_resolve_against_the_state() {
    let (h, current, second) = targets();
    let found = |pane: u32| Ok(PaneId(pane));
    let error = |text: &str| Err(text.to_owned());
    let window = second.to_string();
    let cases = [
        ("%2", found(2)),
        ("%9", error("can't find pane: %9")),
        (&window, found(2)),
        (":1", found(2)),
        (":=1", found(2)),
        ("1", found(2)),
        ("=1", found(2)),
        ("a:0", found(0)),
        ("1:", found(3)),
        ("$2", found(4)),
        ("=$0", found(4)),
        ("$0:1", found(2)),
        ("%x", error("parse: invalid id in target \"%x\"")),
        ("=%x", found(5)),
        (":7", error("can't find window: 7")),
        ("7", error("can't find window: 7")),
        ("zzz", error("can't find session: zzz")),
        ("b:0", error("can't find session: b")),
        ("$9", error("can't find session: $9")),
        ("@9", error("can't find window: @9")),
    ];
    for (text, expected) in cases {
        assert_eq!(aimed(&h, current, text), expected, "{text:?}");
    }
}

#[test]
fn select_window_aims_at_the_window_its_target_names() {
    let (h, current, second) = targets();
    let target: WindowRef = ":1".parse().unwrap();
    let aimed = h.state.aim(&Binding::SelectWindowAt(target), current);
    let expected = Focus {
        session: SessionId(0),
        window: second,
        pane: P2,
    };
    assert_eq!(aimed.ok(), Some(expected));
    let other: WindowRef = "1:".parse().unwrap();
    let aimed = h.state.aim(&Binding::SelectWindowAt(other), current);
    let aimed = aimed.ok().map(|focus| (focus.session, focus.pane));
    assert_eq!(aimed, Some((SessionId(1), P3)));
}

#[test]
fn kill_and_rename_aim_at_what_their_target_names() {
    let (h, current, second) = targets();
    let session = |text: &str| text.parse::<SessionRef>().unwrap();
    let window = |text: &str| text.parse::<WindowRef>().unwrap();
    let rename = |target| Binding::RenameSession {
        target: Some(target),
        name: Some("x".into()),
    };
    let aimed = |binding: Binding| {
        h.state
            .aim(&binding, current)
            .map(|focus| (focus.session, focus.window, focus.pane))
            .map_err(|e| e.to_string())
    };
    assert_eq!(
        aimed(Binding::KillSession(Some(session("1")))),
        Ok((SessionId(1), WindowId(2), P3))
    );
    assert_eq!(
        aimed(rename(session("zzz"))),
        Err("can't find session: zzz".to_owned())
    );
    assert_eq!(
        aimed(rename(session("$9"))),
        Err("can't find session: $9".to_owned())
    );
    assert_eq!(
        aimed(Binding::KillWindow(Some(window(":1")))),
        Ok((SessionId(0), second, P2))
    );
    let rename_window = |text: &str| Binding::RenameWindow {
        target: Some(window(text)),
        name: Some("x".into()),
    };
    assert_eq!(
        aimed(rename_window("@9")),
        Err("can't find window: @9".to_owned())
    );
    assert_eq!(
        aimed(rename_window(":7")),
        Err("can't find window: 7".to_owned())
    );
    for binding in [
        Binding::KillSession(None),
        Binding::RenameWindow {
            target: None,
            name: Some("x".into()),
        },
    ] {
        assert_eq!(aimed(binding), Ok((SessionId(0), WindowId(0), P0)));
    }
}

#[test]
fn a_binding_without_a_target_keeps_its_focus() {
    let (h, current, _) = targets();
    for binding in [
        Binding::KillPane(None),
        Binding::ZoomPane(None),
        Binding::Launch(LaunchBinding::NewWindow { cwd: None }),
        respawn(None),
    ] {
        let aimed = h.state.aim(&binding, current);
        assert_eq!(aimed.ok(), Some(current), "{binding:?}");
    }
}

/// `respawn-pane`, with `-t target` when there is one.
fn respawn(target: Option<&str>) -> Binding {
    Binding::Launch(LaunchBinding::RespawnPane {
        target: target.map(|text| text.parse().expect("a pane target")),
        kill: false,
        cwd: None,
        words: Vec::new(),
    })
}

#[test]
fn respawn_aims_at_the_pane_its_target_names() {
    let (h, current, _) = targets();
    let aimed = |target| {
        let aimed = h.state.aim(&respawn(Some(target)), current);
        aimed.map(|focus| focus.pane).map_err(|e| e.to_string())
    };
    assert_eq!(aimed("%3"), Ok(P3));
    assert_eq!(aimed("%9"), Err("can't find pane: %9".to_owned()));
}

/// Where `binding` aims from `current`, or the error it gives.
fn aim_read(h: &Harness, current: Focus, binding: &Binding) -> Result<Focus, String> {
    h.state.aim(binding, current).map_err(|e| e.to_string())
}

/// Asserts that the binding `aimed_at` makes for a `-t` target aims at
/// the pane it names, `%3`, and fails for a pane that does not exist.
fn assert_aims_at_the_pane(h: &Harness, current: Focus, aimed_at: impl Fn(&str) -> Binding) {
    let gone = aim_read(h, current, &aimed_at("%9"));
    assert_eq!(gone, Err("can't find pane: %9".to_owned()));
    let found = aim_read(h, current, &aimed_at("%3")).map(|focus| focus.pane);
    assert_eq!(found, Ok(P3));
}

#[test]
fn reads_aim_at_what_their_targets_name() {
    let (h, current, second) = targets();
    let session = |name: &str| Some(SessionRef::Name(name.to_owned()));
    let windows = |target| {
        Binding::Read(ReadBinding::ListWindows {
            target,
            format: None,
        })
    };
    let a_active = Ok(current);
    assert_eq!(aim_read(&h, current, &windows(session("a"))), a_active);
    let missing = Err("can't find session: zzz".to_owned());
    assert_eq!(aim_read(&h, current, &windows(session("zzz"))), missing);
    let has = |target| Binding::Read(ReadBinding::HasSession(target));
    assert_eq!(aim_read(&h, current, &has(session("a"))), a_active);
    assert_eq!(aim_read(&h, current, &has(session("zzz"))), missing);
    let one = aim_read(&h, current, &has(session("1"))).map(|focus| focus.pane);
    assert_eq!(one, Ok(P3));
    let capture = |target: &str| {
        Binding::Read(ReadBinding::CapturePane {
            target: Some(target.parse().unwrap()),
            range: CaptureRange::default(),
            escapes: false,
        })
    };
    assert_aims_at_the_pane(&h, current, capture);
    let paste = |target: &str| {
        Binding::Paste(PasteBinding {
            name: None,
            delete: false,
            bracket: true,
            separator: None,
            raw: false,
            target: Some(target.parse().unwrap()),
        })
    };
    assert_aims_at_the_pane(&h, current, paste);
    let panes = Binding::Read(ReadBinding::ListPanes {
        session: false,
        target: Some(":1".parse().unwrap()),
        format: None,
    });
    let aimed = aim_read(&h, current, &panes).map(|focus| focus.window);
    assert_eq!(aimed, Ok(second));
}

#[test]
fn reads_without_a_target_keep_their_focus() {
    let (h, current, _) = targets();
    let reads = [
        Binding::Server(ServerBinding::ListSessions(None)),
        Binding::Server(ServerBinding::ListWindows(None)),
        Binding::Read(ReadBinding::ListPanes {
            session: true,
            target: None,
            format: None,
        }),
        Binding::Read(ReadBinding::HasSession(None)),
        Binding::Read(ReadBinding::CapturePane {
            target: None,
            range: CaptureRange::default(),
            escapes: true,
        }),
    ];
    for binding in reads {
        assert_eq!(aim_read(&h, current, &binding), Ok(current), "{binding:?}");
    }
}

#[test]
fn no_parsed_target_panics_the_resolver() {
    let (h, current, _) = targets();
    let tricky = [
        "",
        ":",
        "=",
        "$4294967295",
        "@4294967295",
        "%4294967295",
        "0:",
        ":0",
        "=:",
        "$0:4294967295",
    ];
    for text in tricky {
        if let Ok(pane) = text.parse::<PaneRef>() {
            let _ = h.state.aim(&Binding::KillPane(Some(pane)), current);
        }
        if let Ok(session) = text.parse::<SessionRef>() {
            let _ = h.state.aim(&Binding::KillSession(Some(session)), current);
        }
        if let Ok(window) = text.parse::<WindowRef>() {
            let _ = h.state.aim(&Binding::SelectWindowAt(window), current);
        }
    }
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
        overrides,
    };
    let command = Command::DisplayMessage {
        client: ClientId(9),
        text: DisplayText::format(format, pane),
        overrides,
    };
    (binding, command)
}

/// The commands the bindings that have no family of their own, apart from
/// those of [`expected`], stand for when the client is `ClientId(9)` and
/// looking at `session` and `pane`.
fn flat_rows(session: SessionId, pane: PaneId) -> Vec<(Binding, Command)> {
    let client = ClientId(9);
    let highlight = HighlightBinding {
        target: None,
        duration_ms: Some(500),
    };
    let option = SetOptionBinding {
        target: None,
        name: "@a".into(),
        value: Some("b".into()),
    };
    vec![
        (Binding::DisplayPanes, Command::DisplayPanes { client }),
        (
            Binding::SwitchClient("t".into()),
            Command::SwitchClient {
                client,
                table: "t".into(),
            },
        ),
        (
            Binding::SwitchSession(SessionRef::Id(SessionId(99))),
            Command::show_session(client, session),
        ),
        (
            Binding::ChooseTree(tree_options(None)),
            Command::ChooseTree {
                client,
                options: tree_options(None),
            },
        ),
        (
            Binding::HighlightPane(highlight),
            Command::HighlightPane {
                pane,
                duration_ms: Some(500),
            },
        ),
        (
            Binding::SetOption(option),
            Command::SetOption {
                session,
                name: "@a".into(),
                value: Some("b".into()),
            },
        ),
        (
            Binding::SendPrefix { second: false },
            Command::SendInput {
                pane,
                bytes: vec![0x02],
                typed: true,
            },
        ),
    ]
}

/// The command one binding of each family stands for when a client is
/// looking at `session`, `window` and `pane`.
fn family_rows(session: SessionId, window: WindowId, pane: PaneId) -> Vec<(Binding, Command)> {
    let enter = CopyBinding::Enter {
        target: None,
        page_up: true,
        exit_at_bottom: false,
    };
    let paste = PasteBinding {
        name: None,
        delete: false,
        bracket: true,
        separator: Some(",".into()),
        raw: true,
        target: None,
    };
    let rotate = Arrange::Rotate {
        target: None,
        down: true,
    };
    vec![
        (
            Binding::Copy(enter),
            Command::EnterCopyMode {
                pane,
                page_up: true,
                exit_at_bottom: false,
            },
        ),
        (Binding::Buffer(BufferBinding::List), Command::ListBuffers),
        (
            Binding::Paste(paste),
            Command::PasteBuffer {
                pane,
                name: None,
                delete: false,
                bracket: true,
                separator: ",".into(),
                raw: true,
                shown: None,
                pin: None,
            },
        ),
        (
            Binding::Arrange(rotate),
            Command::RotateWindow { window, down: true },
        ),
        (
            Binding::Launch(LaunchBinding::NewWindow { cwd: None }),
            Command::NewWindow {
                session,
                index: None,
                command: None,
                cwd: None,
                focus: true,
            },
        ),
        (
            Binding::Read(ReadBinding::HasSession(None)),
            Command::HasSession { session },
        ),
        (
            Binding::Server(ServerBinding::ListSessions(None)),
            Command::ListSessions,
        ),
    ]
}

/// The commands the bindings that run on any focus stand for when the client is `ClientId(9)`
/// and looking at session `s`, window `w` and pane `p`.
fn expected(s: u32, w: u32, p: u32) -> Vec<(Binding, Command)> {
    let (session, window, pane) = (SessionId(s), WindowId(w), PaneId(p));
    let mut table = vec![
        (
            Binding::Detach,
            Command::DetachClient {
                client: ClientId(9),
                from: None,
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
            Binding::stepping(PaneTarget::Next),
            Command::SelectPane {
                window,
                origin: Some(pane),
                target: PaneTarget::Next,
            },
        ),
        (
            Binding::resizing(Direction::Left, 5),
            Command::ResizePane {
                pane,
                direction: Direction::Left,
                cells: 5,
            },
        ),
        (
            Binding::ZoomPane(None),
            Command::ZoomPane { window, pane: None },
        ),
        (Binding::KillPane(None), Command::KillPane { pane }),
        (
            Binding::KillPane(Some(PaneRef::Id(PaneId(99)))),
            Command::KillPane { pane },
        ),
        (
            Binding::Arrange(Arrange::Break {
                source: None,
                focus: false,
            }),
            Command::BreakPane {
                pane,
                to: None,
                focus: false,
            },
        ),
        (
            Binding::Server(ServerBinding::KillServer),
            Command::KillServer,
        ),
    ];
    table.push(message(pane));
    table.extend(kills_and_renames(session, window));
    table.extend(flat_rows(session, pane));
    table.extend(family_rows(session, window, pane));
    table
}

#[test]
fn every_binding_that_runs_acts_on_its_focus() {
    for (s, w, p) in [(1, 2, 3), (4, 5, 6)] {
        let focus = Focus {
            session: SessionId(s),
            window: WindowId(w),
            pane: PaneId(p),
        };
        for (binding, command) in expected(s, w, p) {
            let action = action_at(&binding, ATTACHED, focus);
            assert_eq!(action, BindingAction::Run(command), "{binding:?}");
        }
    }
}

#[test]
fn a_binding_without_its_argument_asks_where_it_is_aimed() {
    let search = Searching {
        pane: PaneId(3),
        direction: SearchDirection::Down,
        count: 2,
    };
    for (line, action) in [
        (
            "rename-session",
            BindingAction::Prompt(Renaming::Session(SessionId(1))),
        ),
        (
            "rename-window",
            BindingAction::Prompt(Renaming::Window(WindowId(2))),
        ),
        (
            "send-keys -X -N 2 search-forward",
            BindingAction::Search(search),
        ),
    ] {
        let binding = parse_command(line).unwrap();
        assert_eq!(action_at(&binding, ATTACHED, FOCUS), action, "{line}");
        assert!(binding.needs_an_argument().is_err(), "{line}");
        let refused = action.without_asking().unwrap_err().to_string();
        assert_eq!(refused, "needs an argument that only a key can ask for");
    }
}

#[test]
fn send_keys_search_without_a_pattern_asks_about_the_pane_it_names() {
    let (h, current, _) = targets();
    let search = parse_command("send-keys -t %2 -X search-forward").unwrap();
    let asking = BindingAction::Search(Searching {
        pane: P2,
        direction: SearchDirection::Down,
        count: 1,
    });
    let action = h.state.action_for(&search, ATTACHED, current);
    assert_eq!(action.unwrap(), asking);
}

#[test]
fn nothing_to_do_is_said_as_such() {
    let h = Harness::with_session();
    let focus = h.state.focus_of_pane(P0).unwrap();
    for line in [
        "send-keys ''",
        "send-prefix -2",
        "if-pane-command nomatch 'resize-pane -Z'",
    ] {
        let binding = parse_command(line).unwrap();
        let action = h.state.action_for(&binding, ATTACHED, focus);
        assert_eq!(action.unwrap(), BindingAction::Nothing, "{line}");
    }
}

#[test]
fn a_target_or_pane_that_is_gone_is_an_error() {
    let h = Harness::with_session();
    let focus = h.state.focus_of_pane(P0).unwrap();
    let rename = parse_command("rename-window -t @9").unwrap();
    let err = h.state.action_for(&rename, ATTACHED, focus).unwrap_err();
    assert_eq!(err.to_string(), "can't find window: @9");
    let typing = parse_command("send-keys x").unwrap();
    let err = h.state.aimed_action(&typing, ATTACHED, FOCUS).unwrap_err();
    assert_eq!(err.to_string(), "can't find pane: %3");
}

#[test]
fn a_branch_not_taken_yet_is_taken() {
    let h = Harness::with_session();
    let focus = h.state.focus_of_pane(P0).unwrap();
    let line = "if-pane-command nomatch 'resize-pane -Z' kill-pane";
    let branch = parse_command(line).unwrap();
    let killed = BindingAction::Run(Command::KillPane { pane: P0 });
    let action = h.state.action_for(&branch, ATTACHED, focus);
    assert_eq!(action.unwrap(), killed);
    let action = h.state.aimed_action(&branch, ATTACHED, focus);
    assert_eq!(action.unwrap(), killed);
}
