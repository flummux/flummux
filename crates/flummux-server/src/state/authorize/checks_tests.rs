//! What the policy is asked about every command: which kinds, in which
//! order, and what each is judged on.

use std::collections::HashSet;

use flummux_protocol::{ReportedState, Size};

use super::super::harness::{
    Harness, INPUT_BACKLOG, P0, P1, Policy, agent, human, new_session, new_window, select_window,
    set_option, split, type_into,
};
use crate::command::{
    Actor, Axis, CaptureRange, Check, Command, CommandError, CommandKind, Direction, LayoutChoice,
    MessageOverrides, PaneFields, PaneScope, PaneTarget, WaitFor, WindowScope, tree_options,
};
use crate::copy::{AtCell, CopyAction, CopySearch};
use crate::floating::question::tests::asks as question;
use crate::model::{AgentId, ClientId, PaneId, SessionId, WindowId};
use crate::policy::{Access, HIGHLIGHT_LIMIT};
use crate::settings::ServerConfig;
use crate::state::buffers::tests::writing;
use crate::testing::config_from;
use CommandKind as Kind;

const C1: ClientId = ClientId(1);
const S0: SessionId = SessionId(0);
const W0: WindowId = WindowId(0);

/// Commands, each with the kinds the policy is asked about it in the scene
/// of [`made_by`], in order.
type Cases = Vec<(Command, &'static [CommandKind])>;

/// Client 1 viewing `$0`, whose `@0` holds `%0`, zoomed, and `%1`, beside
/// session `$1` (`b`). `$0` has `destroy-unattached` on, and the newest
/// automatic paste buffer and one named `n` exist. `maker` made all of it.
fn made_by(maker: Actor) -> Harness {
    let config = config_from("[agents]\nallow = [\"buffer.write\"]\n");
    let mut h = Harness::configured(config, INPUT_BACKLOG);
    let _rx = h.client(1, 80, 24);
    let buffer = |name: Option<&str>| set_buffer(name, false, None);
    for made in [
        new_session(Some("a")),
        split(0, Axis::LeftRight, false),
        new_session(Some("b")),
        Command::ZoomPane {
            window: W0,
            pane: None,
        },
        buffer(None),
        buffer(Some("n")),
    ] {
        h.run(maker, made.clone())
            .unwrap_or_else(|err| panic!("{made:?}: {err}"));
    }
    h.attach(1, Some("a")).unwrap();
    h.run(human(1), set_option(0, "destroy-unattached", Some("on")))
        .unwrap();
    h
}

fn set_buffer(name: Option<&str>, append: bool, clipboard: Option<ClientId>) -> Command {
    writing(name, "x", append, clipboard.map(|client| client.0))
}

fn paste(name: Option<&str>, delete: bool) -> Command {
    Command::PasteBuffer {
        pane: P0,
        name: name.map(str::to_owned),
        delete,
        bracket: true,
        separator: "\r".into(),
        raw: false,
        shown: None,
        pin: None,
    }
}

fn copy(name: &str, clipboard: Option<ClientId>) -> Command {
    Command::CopyModeAction {
        pane: P0,
        action: CopyAction::from_name(name).unwrap(),
        count: 1,
        clipboard,
    }
}

fn attach(session: u32) -> Command {
    Command::show_session(C1, SessionId(session))
}

fn join(beside: PaneId, focus: bool) -> Command {
    Command::JoinPane {
        pane: P1,
        beside,
        axis: Axis::LeftRight,
        focus,
    }
}

fn swap(with: PaneId, focus: bool) -> Command {
    Command::SwapPane {
        pane: P0,
        with,
        focus,
    }
}

fn respawn(kill: bool) -> Command {
    Command::RespawnPane {
        pane: P0,
        kill,
        command: None,
        cwd: None,
    }
}

/// A case for every command.
fn every_command() -> Cases {
    [
        client_and_session_cases(),
        window_cases(),
        moving_cases(),
        pane_cases(),
        read_cases(),
        buffer_and_copy_mode_cases(),
    ]
    .concat()
}

fn client_and_session_cases() -> Cases {
    let detach = Command::DetachClient {
        client: C1,
        from: None,
    };
    let resize = Command::ResizeClient {
        client: C1,
        size: Size::new(80, 24),
    };
    let switch = Command::SwitchClient {
        client: C1,
        table: "prefix".into(),
    };
    let message = Command::DisplayMessage {
        client: C1,
        text: String::from("hi").into(),
        overrides: MessageOverrides::default(),
    };
    let tree = Command::ChooseTree {
        client: C1,
        options: tree_options(None),
    };
    let reload = Command::SourceFile {
        path: None,
        requester: None,
    };
    let rename = Command::RenameSession {
        session: S0,
        name: "c".into(),
    };
    let unattached = |value| set_option(0, "destroy-unattached", value);
    vec![
        (Command::PromptUser(question(&["a"])), &[Kind::PromptUser]),
        (
            Command::ReportState {
                state: ReportedState::Working,
            },
            &[Kind::ReportState],
        ),
        (new_session(None), &[Kind::NewSession]),
        (attach(1), &[Kind::AttachClient, Kind::KillSession]),
        (attach(9), &[Kind::AttachClient, Kind::KillSession]),
        (attach(0), &[Kind::AttachClient]),
        (detach, &[Kind::DetachClient, Kind::KillSession]),
        (resize, &[Kind::ResizeClient]),
        (switch, &[Kind::SwitchClient]),
        (message, &[Kind::DisplayMessage]),
        (
            Command::DisplayPanes { client: C1 },
            &[Kind::DisplayMessage],
        ),
        (tree, &[Kind::DisplayMessage]),
        (reload, &[Kind::SourceFile]),
        (Command::KillServer, &[Kind::KillServer]),
        (Command::KillSession { session: S0 }, &[Kind::KillSession]),
        (rename, &[Kind::RenameSession]),
        (set_option(0, "@x", Some("on")), &[Kind::SetOption]),
        (
            unattached(Some("on")),
            &[Kind::SetOption, Kind::KillSession],
        ),
        (unattached(Some("off")), &[Kind::SetOption]),
        (unattached(None), &[Kind::SetOption]),
    ]
}

fn window_cases() -> Cases {
    let layout = Command::SelectLayout {
        window: W0,
        choice: LayoutChoice::Next,
    };
    let rotate = Command::RotateWindow {
        window: W0,
        down: true,
    };
    let rename = Command::RenameWindow {
        window: W0,
        name: "w".into(),
    };
    vec![
        (new_window(0, false), &[Kind::NewWindow]),
        (new_window(0, true), &[Kind::NewWindow, Kind::SelectWindow]),
        (select_window(W0), &[Kind::SelectWindow]),
        (
            Command::ZoomPane {
                window: W0,
                pane: None,
            },
            &[Kind::ZoomPane],
        ),
        (
            Command::ZoomPane {
                window: W0,
                pane: Some(P0),
            },
            &[Kind::ZoomPane, Kind::SelectPane],
        ),
        (layout, &[Kind::WindowLayout, Kind::ZoomPane]),
        (
            rotate,
            &[Kind::WindowLayout, Kind::SelectPane, Kind::ZoomPane],
        ),
        (Command::KillWindow { window: W0 }, &[Kind::KillWindow]),
        (rename, &[Kind::RenameWindow]),
    ]
}

fn moving_cases() -> Cases {
    let break_out = |focus| Command::BreakPane {
        pane: P0,
        to: None,
        focus,
    };
    vec![
        (break_out(false), &[Kind::BreakPane, Kind::ZoomPane]),
        (
            break_out(true),
            &[Kind::BreakPane, Kind::SelectWindow, Kind::ZoomPane],
        ),
        (join(P0, false), &[Kind::JoinPane, Kind::ZoomPane]),
        (
            join(P0, true),
            &[
                Kind::JoinPane,
                Kind::SelectPane,
                Kind::SelectWindow,
                Kind::ZoomPane,
            ],
        ),
        (swap(P1, false), &[Kind::SwapPane, Kind::ZoomPane]),
        (
            swap(P1, true),
            &[Kind::SwapPane, Kind::SelectPane, Kind::ZoomPane],
        ),
        (swap(P0, true), &[Kind::SwapPane, Kind::ZoomPane]),
    ]
}

fn pane_cases() -> Cases {
    let select = Command::SelectPane {
        window: W0,
        origin: None,
        target: PaneTarget::Next,
    };
    let resize = Command::ResizePane {
        pane: P0,
        direction: Direction::Left,
        cells: 1,
    };
    let highlight = Command::HighlightPane {
        pane: P0,
        duration_ms: None,
    };
    let splitting = |focus| split(0, Axis::LeftRight, focus);
    vec![
        (type_into(0), &[Kind::SendInput]),
        (splitting(false), &[Kind::SplitPane, Kind::ZoomPane]),
        (
            splitting(true),
            &[Kind::SplitPane, Kind::SelectPane, Kind::ZoomPane],
        ),
        (select, &[Kind::SelectPane]),
        (resize, &[Kind::ResizePane, Kind::ZoomPane]),
        (
            Command::KillPane { pane: P0 },
            &[Kind::KillPane, Kind::ZoomPane],
        ),
        (respawn(false), &[Kind::RespawnPane]),
        (respawn(true), &[Kind::RespawnPane, Kind::KillPane]),
        (highlight, &[Kind::HighlightPane]),
        (
            Command::ScrollPane { pane: P0, lines: 1 },
            &[Kind::ScrollPane],
        ),
    ]
}

fn read_cases() -> Cases {
    let windows = Command::ListWindows {
        scope: WindowScope::All,
    };
    let panes = Command::ListPanes {
        scope: PaneScope::Pane(P0),
        fields: PaneFields::ALL,
    };
    let capture = Command::CapturePane {
        pane: P0,
        range: CaptureRange::default(),
        escapes: false,
    };
    let wait = Command::WaitPane {
        pane: P0,
        until: WaitFor::from_wire(None, None, true, 1_000, None).expect("in bounds"),
    };
    vec![
        (Command::ListSessions, &[Kind::ServerList]),
        (windows, &[Kind::ServerList]),
        (panes, &[Kind::ServerList]),
        (Command::HasSession { session: S0 }, &[Kind::ServerList]),
        (capture, &[Kind::CapturePane]),
        (wait, &[Kind::CapturePane]),
    ]
}

fn buffer_and_copy_mode_cases() -> Cases {
    let rename = Command::RenameBuffer {
        name: None,
        new_name: "n".into(),
        pin: None,
    };
    let delete = Command::DeleteBuffer {
        name: None,
        pin: None,
    };
    let enter = Command::EnterCopyMode {
        pane: P0,
        page_up: false,
        exit_at_bottom: false,
    };
    let at = Command::CopyModeAt {
        pane: P0,
        col: 0,
        row: 0,
        then: AtCell::Move,
    };
    let search = Command::CopyModeSearch {
        pane: P0,
        search: CopySearch::Again,
        count: 1,
    };
    vec![
        (set_buffer(Some("n"), false, None), &[Kind::BufferWrite]),
        (set_buffer(None, true, None), &[Kind::BufferWrite]),
        (
            set_buffer(Some("n"), false, Some(C1)),
            &[Kind::BufferWrite, Kind::ClientClipboard],
        ),
        (rename, &[Kind::BufferWrite]),
        (delete, &[Kind::BufferWrite]),
        (Command::ListBuffers, &[Kind::BufferRead]),
        (
            Command::ListAgentActivity {
                agent: None,
                refused: false,
            },
            &[Kind::AgentActivity],
        ),
        (paste(None, false), &[Kind::SendInput, Kind::BufferRead]),
        (
            paste(Some("n"), true),
            &[Kind::SendInput, Kind::BufferRead, Kind::BufferWrite],
        ),
        (enter, &[Kind::ScrollPane]),
        (at, &[Kind::ScrollPane]),
        (copy("cancel", Some(C1)), &[Kind::ScrollPane]),
        (
            copy("append-selection", None),
            &[Kind::ScrollPane, Kind::BufferWrite],
        ),
        (
            copy("append-selection", Some(C1)),
            &[Kind::ScrollPane, Kind::BufferWrite, Kind::ClientClipboard],
        ),
        (search, &[Kind::ScrollPane, Kind::CapturePane]),
    ]
}

/// A configuration that asks a person about every kind that can be asked
/// about, with the lines `more` in its `[agents]` table.
fn asking_everything(more: &str) -> ServerConfig {
    let kinds: Vec<String> = Kind::ALL
        .into_iter()
        .filter(|kind| kind.access() != Access::Input)
        .map(|kind| format!("\"{kind}\""))
        .collect();
    config_from(&format!(
        "[agents]\nrequest = [{}]\ninput = \"confirm\"\n{more}",
        kinds.join(", ")
    ))
}

/// The kind agent 7 is refused when it runs `cmd`; `None` when it is not
/// refused.
fn refused(h: &Harness, cmd: &Command) -> Option<CommandKind> {
    match h.state.authorize(&agent(7), cmd) {
        Ok(_) => None,
        Err(CommandError::Denied(denied)) => Some(denied.kind),
        Err(err) => panic!("{cmd:?}: {err}"),
    }
}

/// The kinds a person is asked about when agent 7 runs `cmd`.
fn asks(h: &Harness, cmd: &Command) -> Vec<CommandKind> {
    h.state.authorize(&agent(7), cmd).unwrap()
}

#[test]
fn the_policy_is_asked_every_check_of_every_command_in_order() {
    let mut h = made_by(human(1));
    h.state.config.policy = asking_everything("").policy;
    let cases = every_command();
    let variants: HashSet<_> = cases
        .iter()
        .map(|(cmd, _)| std::mem::discriminant(cmd))
        .collect();
    assert_eq!(variants.len(), 49, "a case for every command");
    for (cmd, kinds) in cases {
        assert_eq!(asks(&h, &cmd), kinds, "{cmd:?}");
        assert_eq!(h.state.authorize(&human(1), &cmd).unwrap(), [], "{cmd:?}");
    }
}

#[test]
fn a_check_names_what_it_is_judged_on_exactly_when_its_kind_depends_on_it() {
    for (cmd, _) in every_command() {
        for check in cmd.checks() {
            if let Check::Kind(kind, on) = check {
                let depends = matches!(kind.access(), Access::OwnPanes | Access::Input);
                assert_eq!(on.is_some(), depends, "{kind} of {cmd:?}");
            }
        }
    }
}

#[test]
fn by_default_an_agent_is_refused_the_first_check_its_own_things_do_not_pass() {
    let own = |kind: &Kind| !matches!(kind.access(), Access::Dangerous | Access::ConfirmOnly);
    let safe = |kind: &Kind| kind.access() == Access::Safe;
    for (maker, passes) in [(agent(7), own as fn(&Kind) -> bool), (human(1), safe)] {
        let mut h = made_by(maker);
        h.state.config.policy = Policy::safe();
        for (cmd, kinds) in every_command() {
            let first = kinds.iter().copied().find(|kind| !passes(kind));
            assert_eq!(refused(&h, &cmd), first, "{cmd:?} on what {maker:?} made");
        }
    }
}

#[test]
fn the_bounds_on_an_agent_refuse_only_what_adds_to_them() {
    let mut h = made_by(human(1));
    h.state.config.policy = asking_everything("pane-limit = 0\n").policy;
    let now = h.state.clock.now();
    for _ in 0..HIGHLIGHT_LIMIT {
        h.state.highlights.record(AgentId(7), now);
    }
    for (cmd, kinds) in every_command() {
        let bounded = matches!(
            kinds[0],
            Kind::NewSession | Kind::NewWindow | Kind::SplitPane | Kind::HighlightPane
        );
        assert_eq!(refused(&h, &cmd), bounded.then_some(kinds[0]), "{cmd:?}");
    }
}

#[test]
fn a_split_past_the_pane_limit_is_refused_its_unzoom_first() {
    let mut h = made_by(human(1));
    h.state.config.policy = config_from("[agents]\npane-limit = 0\n").policy;
    let cmd = split(0, Axis::LeftRight, false);
    assert_eq!(refused(&h, &cmd), Some(Kind::ZoomPane));
}

#[test]
fn a_command_on_what_does_not_exist_is_judged_as_on_a_persons() {
    let mut h = Harness::safe();
    let _rx = h.client(1, 80, 24);
    for (cmd, kinds) in every_command() {
        let only_adds = matches!(
            cmd,
            Command::ListBuffers | Command::SetBuffer { name: Some(_), .. }
        );
        if kinds[0].access() != Access::Safe && !only_adds {
            assert_eq!(refused(&h, &cmd), Some(kinds[0]), "{cmd:?}");
        }
    }
}

#[test]
fn what_a_command_would_not_do_now_is_not_asked() {
    let (mut h, _rx) = Harness::viewing_agent_split();
    h.state.config.policy = asking_everything("").policy;
    let rotate = Command::RotateWindow {
        window: W0,
        down: true,
    };
    let detach = Command::DetachClient {
        client: C1,
        from: None,
    };
    let cases: Cases = vec![
        (split(0, Axis::LeftRight, false), &[Kind::SplitPane]),
        (Command::KillPane { pane: P0 }, &[Kind::KillPane]),
        (rotate, &[Kind::WindowLayout, Kind::SelectPane]),
        (detach, &[Kind::DetachClient]),
        (paste(None, true), &[Kind::SendInput]),
        (
            paste(Some("gone"), true),
            &[Kind::SendInput, Kind::BufferRead, Kind::BufferWrite],
        ),
    ];
    for (cmd, kinds) in cases {
        assert_eq!(asks(&h, &cmd), kinds, "{cmd:?}");
    }
}

#[test]
fn a_join_between_two_zoomed_windows_asks_about_the_zoom_once() {
    let mut h = made_by(human(1));
    let (window, pane) = h.new_window(0, false);
    h.split(pane.0, Axis::LeftRight, false);
    h.run(human(1), Command::ZoomPane { window, pane: None })
        .unwrap();
    h.state.config.policy = asking_everything("").policy;
    assert_eq!(
        asks(&h, &join(pane, false)),
        [Kind::JoinPane, Kind::ZoomPane]
    );
}
