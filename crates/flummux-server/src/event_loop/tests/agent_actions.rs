//! The action requests an agent sends, mapped in `agent/actions.rs`.

use std::path::PathBuf;

use flummux_protocol::{
    AgentReply, AgentRequest, LayoutStep, MessageKind, MessagePosition, PaneDirection, PaneStep,
    PanesOf, PresetLayout, SplitAxis, SwapWith,
};

use super::agent::{Scene, agent};
use super::keys::cell_at;
use super::wire::Wire;
use super::*;
use crate::layout::Rect;
use crate::pty::SpawnError;
use crate::testing::config_from;

/// Why an agent may not resize, zoom, scroll, break or join another's pane.
const CHANGE: &str =
    "agents may not change a pane they did not create unless allowed in [agents] allow";
/// Why an agent may not close another's pane.
const CLOSE: &str =
    "agents may not close a pane they did not create unless allowed in [agents] allow";
/// Why an agent may not close a session or window with another's pane.
const CLOSE_ALL: &str = "agents may not close a session or window with a pane they did not \
                         create unless allowed in [agents] allow";
/// Why an agent may not rename a session or window with another's pane.
const RENAME_ALL: &str = "agents may not rename a session or window with a pane they did not \
                          create unless allowed in [agents] allow";
/// Why an agent may not set an option of a session with another's pane.
const OPTION: &str = "agents may not set an option of a session with a pane they did not \
                      create unless allowed in [agents] allow";
/// Why an agent may not start a program in another's pane.
const RESPAWN: &str =
    "agents may not start a program in a pane they did not create unless allowed in [agents] allow";
/// Why an agent may not move the focus.
const FOCUS: &str = "agents may not move a human's focus unless allowed in [agents] allow";
/// Why an agent may not show a message to a client.
const MESSAGE: &str =
    "agents may not put text on a human's screen unless allowed in [agents] allow";
/// Why an agent may not detach a client.
const DETACH: &str = "agents may not control clients unless allowed in [agents] allow";
/// Why an agent may not stop the server.
const STOP: &str = "agents may not stop the server unless allowed in [agents] allow";
/// What an agent started outside any pane is told for a missing target.
const NO_ORIGIN: &str = "no target pane: this agent was not started inside a pane";
/// What an agent is told for a relative `cwd` of `rel`.
const RELATIVE: &str = "cwd rel is relative: give an absolute directory";

/// Why an agent may not rearrange a window with another's pane.
const REARRANGE: &str = "agents may not rearrange a window with a pane they did not create \
                         unless allowed in [agents] allow";
/// Why an agent may not swap another's pane.
const SWAP: &str =
    "agents may not move a pane they did not create unless allowed in [agents] allow";

/// The person's client.
const PERSON: u64 = 1;
/// The agent's client.
const AGENT: u64 = 2;

/// A state run step by step with client 1, a person attached to session
/// `w` (`$0 @0 %0`), and client 2, an agent started in `%0` that has made
/// session `$1` (`@1 %1`) and split `%1` into `%2`, every pane started.
struct Stage {
    wire: Wire,
    /// The id of the agent's next request.
    next_id: u64,
}

impl Stage {
    /// Sets the scene under the `[agents]` lines `agents`, with the status
    /// bar off.
    fn new(agents: &str) -> Stage {
        Stage::configured(&format!(
            "[options]\nstatus = \"off\"\nmessage.type = \"line\"\n[agents]\n{agents}\n"
        ))
    }

    /// Sets the scene under the configuration `toml`.
    fn configured(toml: &str) -> Stage {
        let mut wire = Wire::connect(config_from(toml), INPUT_BACKLOG, 2);
        wire.request(PERSON, new_session(true));
        wire.state.start_queued_panes();
        wire.hello(AGENT, Some(0));
        let welcome = ServerMessage::AgentWelcome { agent: 0 };
        assert_eq!(wire.queued(AGENT), [welcome]);
        let mut stage = Stage { wire, next_id: 1 };
        let own = AgentReply::SessionCreated {
            session: 1,
            window: 1,
            pane: 1,
        };
        assert_eq!(stage.ask(new_session_of(None, None, None)), Ok(own));
        let split = split_of(Some(1), None);
        assert_eq!(stage.ask(split), Ok(AgentReply::PaneCreated { pane: 2 }));
        stage.wire.queued(PERSON);
        stage
    }

    /// The id of the agent's next request, counted as sent.
    fn take_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// Sends `request` from the agent, starts the panes it queued and
    /// returns the one reply it got.
    fn ask(&mut self, request: AgentRequest) -> Result<AgentReply, String> {
        let id = self.take_id();
        self.wire.ask(AGENT, id, request)
    }

    /// Asserts that the person was shown nothing and not detached.
    fn assert_person_untouched(&mut self) {
        assert_eq!(self.wire.shown(PERSON), (None, None));
    }
}

/// A `NewSession` request.
fn new_session_of(
    name: Option<String>,
    command: Option<Vec<String>>,
    cwd: Option<PathBuf>,
) -> AgentRequest {
    AgentRequest::NewSession { name, command, cwd }
}

/// A `NewWindow` request in `session` that leaves the focus as it is.
fn new_window_of(session: Option<u32>, cwd: Option<PathBuf>) -> AgentRequest {
    AgentRequest::NewWindow {
        session,
        command: None,
        cwd,
        focus: false,
    }
}

/// A left/right `SplitPane` request of `pane` that leaves the focus as it
/// is.
fn split_of(pane: Option<u32>, cwd: Option<PathBuf>) -> AgentRequest {
    AgentRequest::SplitPane {
        pane,
        axis: SplitAxis::LeftRight,
        command: None,
        cwd,
        focus: false,
    }
}

/// A `RespawnPane` request of `pane` that runs its last command again, in
/// `cwd` when given, stopping a program that runs there when `kill`.
fn respawn_of(pane: u32, kill: bool, cwd: Option<PathBuf>) -> AgentRequest {
    AgentRequest::RespawnPane {
        pane: Some(pane),
        kill,
        command: None,
        cwd,
    }
}

/// Why an agent may not highlight another's pane.
const HIGHLIGHT: &str =
    "agents may not highlight a pane they did not create unless allowed in [agents] allow";

/// A `HighlightPane` request of `pane` for `duration_ms`.
fn highlight(pane: Option<u32>, duration_ms: Option<u32>) -> AgentRequest {
    AgentRequest::HighlightPane { pane, duration_ms }
}

/// The reply to request `id`.
fn answered(id: u64, result: Result<AgentReply, String>) -> ServerMessage {
    ServerMessage::AgentReply { id, result }
}

/// The safe kinds' requests, each on the person's session where it has a
/// target, and their replies.
fn safe_rows() -> [(AgentRequest, AgentReply); 2] {
    [
        (
            new_session_of(None, None, None),
            AgentReply::SessionCreated {
                session: 2,
                window: 2,
                pane: 3,
            },
        ),
        (
            new_window_of(Some(0), None),
            AgentReply::WindowCreated { window: 2, pane: 3 },
        ),
    ]
}

/// An own-panes kind's request.
struct OwnPanes {
    /// The kind, as `[agents]` spells it.
    kind: &'static str,
    /// The request on the pane, window or session with this id.
    on: fn(u32) -> AgentRequest,
    /// The id of the agent's own target.
    own: u32,
    /// The reply on the agent's own target.
    made: AgentReply,
    /// Why it is refused on another's target.
    reason: &'static str,
}

impl OwnPanes {
    /// What the agent is told for the request on another's target.
    fn denial(&self) -> Result<AgentReply, String> {
        Err(format!("{} denied: {}", self.kind, self.reason))
    }
}

/// The own-panes kinds' requests, on the agent's `%2`, `@1` or `$1` and on
/// the person's `%0`, `@0` or `$0`.
fn own_rows() -> impl Iterator<Item = OwnPanes> {
    pane_rows()
        .into_iter()
        .chain(window_and_session_rows())
        .chain(arrange_rows())
}

/// The own-panes kinds' requests that arrange panes: a layout aims at a
/// window, a swap at a pane.
fn arrange_rows() -> [OwnPanes; 2] {
    [
        OwnPanes {
            kind: "window.layout",
            on: |window| AgentRequest::SelectLayout {
                window: Some(window),
                layout: LayoutStep::Next,
            },
            own: 1,
            made: AgentReply::Done,
            reason: REARRANGE,
        },
        OwnPanes {
            kind: "pane.swap",
            on: |pane| AgentRequest::SwapPane {
                pane: Some(pane),
                with: SwapWith::Next,
                focus: false,
            },
            own: 2,
            made: AgentReply::Done,
            reason: SWAP,
        },
    ]
}

/// The own-panes kinds' requests that aim at a pane.
fn pane_rows() -> [OwnPanes; 5] {
    [
        OwnPanes {
            kind: "pane.resize",
            on: |pane| AgentRequest::ResizePane {
                pane: Some(pane),
                direction: PaneDirection::Left,
                cells: 1,
            },
            own: 2,
            made: AgentReply::Done,
            reason: CHANGE,
        },
        OwnPanes {
            kind: "pane.scroll",
            on: |pane| AgentRequest::ScrollPane {
                pane: Some(pane),
                lines: 1,
            },
            own: 2,
            made: AgentReply::Done,
            reason: CHANGE,
        },
        OwnPanes {
            kind: "pane.kill",
            on: |pane| AgentRequest::KillPane { pane: Some(pane) },
            own: 2,
            made: AgentReply::Done,
            reason: CLOSE,
        },
        OwnPanes {
            kind: "pane.break",
            on: |pane| AgentRequest::BreakPane {
                pane: Some(pane),
                focus: false,
            },
            own: 2,
            made: AgentReply::WindowCreated { window: 2, pane: 2 },
            reason: CHANGE,
        },
        OwnPanes {
            kind: "pane.join",
            on: |pane| AgentRequest::JoinPane {
                pane: Some(pane),
                beside: 1,
                axis: SplitAxis::TopBottom,
                focus: false,
            },
            own: 2,
            made: AgentReply::Done,
            reason: CHANGE,
        },
    ]
}

/// The own-panes kinds' requests that aim at a window or a session.
fn window_and_session_rows() -> [OwnPanes; 6] {
    [
        OwnPanes {
            kind: "pane.zoom",
            on: |window| AgentRequest::ZoomPane {
                window: Some(window),
            },
            own: 1,
            made: AgentReply::Done,
            reason: CHANGE,
        },
        OwnPanes {
            kind: "window.kill",
            on: |window| AgentRequest::KillWindow {
                window: Some(window),
            },
            own: 1,
            made: AgentReply::Done,
            reason: CLOSE_ALL,
        },
        OwnPanes {
            kind: "window.rename",
            on: |window| AgentRequest::RenameWindow {
                window: Some(window),
                name: "x".into(),
            },
            own: 1,
            made: AgentReply::Done,
            reason: RENAME_ALL,
        },
        OwnPanes {
            kind: "session.kill",
            on: |session| AgentRequest::KillSession {
                session: Some(session),
            },
            own: 1,
            made: AgentReply::Done,
            reason: CLOSE_ALL,
        },
        OwnPanes {
            kind: "session.rename",
            on: |session| AgentRequest::RenameSession {
                session: Some(session),
                name: "x".into(),
            },
            own: 1,
            made: AgentReply::Done,
            reason: RENAME_ALL,
        },
        OwnPanes {
            kind: "session.option",
            on: |session| AgentRequest::SetOption {
                session: Some(session),
                name: "@x".into(),
                value: Some("1".into()),
            },
            own: 1,
            made: AgentReply::Done,
            reason: OPTION,
        },
    ]
}

/// The dangerous kinds' requests, each on the agent's own target, and why
/// each is refused by default.
fn dangerous_rows() -> [(&'static str, AgentRequest, &'static str); 6] {
    [
        (
            "client.message",
            AgentRequest::DisplayMessage {
                session: Some(0),
                text: "hi".into(),
                kind: None,
                position: None,
                display_time_ms: None,
            },
            MESSAGE,
        ),
        (
            "client.detach",
            AgentRequest::DetachClient { session: Some(0) },
            DETACH,
        ),
        (
            "pane.focus",
            AgentRequest::SelectPane {
                pane: Some(1),
                step: Some(PaneStep::Next),
            },
            FOCUS,
        ),
        (
            "pane.focus",
            AgentRequest::RotateWindow {
                window: Some(1),
                down: false,
            },
            FOCUS,
        ),
        (
            "window.focus",
            AgentRequest::SelectWindow { window: Some(1) },
            FOCUS,
        ),
        ("server.kill", AgentRequest::KillServer, STOP),
    ]
}

#[test]
fn each_action_kind_keeps_its_default() {
    for (request, made) in safe_rows() {
        let sent = format!("{request:?}");
        assert_eq!(Stage::new("").ask(request), Ok(made), "{sent}");
    }
    for row in own_rows() {
        let own = Stage::new("").ask((row.on)(row.own));
        assert_eq!(own, Ok(row.made.clone()), "{} on its own", row.kind);
        let theirs = Stage::new("").ask((row.on)(0));
        assert_eq!(theirs, row.denial(), "{} on a person's", row.kind);
    }
    for (kind, request, reason) in dangerous_rows() {
        let denial = Err(format!("{kind} denied: {reason}"));
        let mut w = Stage::new("");
        assert_eq!(w.ask(request.clone()), denial, "{kind}");
        w.assert_person_untouched();
        let allowed = format!("allow = [\"{kind}\"]");
        let done = Ok(AgentReply::Done);
        assert_eq!(Stage::new(&allowed).ask(request), done, "{kind} allowed");
    }
}

#[test]
fn source_file_is_denied_unconfirmed_and_when_no_client_can_be_asked() {
    let unconfirmed = "config.reload denied: agents may not run this command: it needs the \
                       user's confirmation, so it can only be put in [agents] request";
    let requested = "config.reload denied: needs the user's confirmation, and no client is \
                     attached to ask";
    let configs = [
        ("", unconfirmed),
        ("request = [\"config.reload\"]", requested),
    ];
    for (toml, denial) in configs {
        let mut w = Stage::new(toml);
        w.wire
            .request(PERSON, ClientMessage::Input(b"\x02d".to_vec()));
        for path in [Some(PathBuf::from("/c.toml")), None] {
            let request = AgentRequest::SourceFile { path };
            assert_eq!(w.ask(request), Err(denial.to_owned()), "{toml:?}");
        }
    }
}

#[test]
fn missing_ids_read_like_a_persons_where_policy_answers_first() {
    for row in own_rows() {
        let missing = Stage::new("").ask((row.on)(9));
        assert_eq!(missing, row.denial(), "{} on a missing id", row.kind);
    }
    let not_found = [
        (
            AgentRequest::SelectPane {
                pane: Some(9),
                step: None,
            },
            "can't find pane: %9",
        ),
        (
            AgentRequest::SelectWindow { window: Some(9) },
            "can't find window: @9",
        ),
        (new_window_of(Some(9), None), "can't find session: $9"),
    ];
    for (request, error) in not_found {
        let sent = format!("{request:?}");
        assert_eq!(Stage::new("").ask(request), Err(error.to_owned()), "{sent}");
    }
}

/// The ids of the panes of window `@1`, in layout order.
fn agents_order(stage: &mut Stage) -> Vec<u32> {
    let list = AgentRequest::ListPanes {
        scope: PanesOf::Window(Some(1)),
    };
    match stage.ask(list) {
        Ok(AgentReply::Panes { panes }) => panes.iter().map(|pane| pane.id).collect(),
        other => panic!("expected the panes of @1, got {other:?}"),
    }
}

#[test]
fn an_agent_arranges_its_own_window_by_the_requests_it_sends() {
    let mut w = Stage::new("allow = [\"pane.focus\"]");
    assert_eq!(agents_order(&mut w), [1, 2]);
    let swap = |pane, with, focus| AgentRequest::SwapPane { pane, with, focus };
    let done = Ok(AgentReply::Done);
    assert_eq!(w.ask(swap(Some(2), SwapWith::Pane(1), false)), done);
    assert_eq!(agents_order(&mut w), [2, 1]);
    assert_eq!(w.ask(swap(Some(2), SwapWith::Previous, true)), done);
    assert_eq!(agents_order(&mut w), [1, 2]);
    assert_eq!(w.ask(swap(Some(1), SwapWith::Next, false)), done);
    assert_eq!(agents_order(&mut w), [2, 1]);

    let rotate = AgentRequest::RotateWindow {
        window: Some(1),
        down: true,
    };
    assert_eq!(w.ask(rotate), done);
    assert_eq!(agents_order(&mut w), [1, 2]);
    let layout = |layout| AgentRequest::SelectLayout {
        window: Some(1),
        layout,
    };
    let tiled = layout(LayoutStep::Preset(PresetLayout::Tiled));
    assert_eq!(w.ask(tiled), done);
    for step in [LayoutStep::Next, LayoutStep::Previous] {
        assert_eq!(w.ask(layout(step)), done);
    }
    w.assert_person_untouched();
}

#[test]
fn an_agents_swap_names_a_missing_pane_like_a_person() {
    let swap = AgentRequest::SwapPane {
        pane: Some(2),
        with: SwapWith::Pane(9),
        focus: false,
    };
    let denied = Err(format!("pane.swap denied: {SWAP}"));
    assert_eq!(Stage::new("").ask(swap.clone()), denied);
    let allowed = Stage::new("allow = [\"pane.swap\"]").ask(swap);
    assert_eq!(allowed, Err("can't find pane: %9".to_owned()));
}

#[test]
fn an_agents_swap_without_a_target_names_its_origin_pane() {
    let swap = AgentRequest::SwapPane {
        pane: None,
        with: SwapWith::Next,
        focus: false,
    };
    let mut w = Stage::new("");
    assert_eq!(w.ask(swap), Err(format!("pane.swap denied: {SWAP}")));
}

/// Every targeted action request with a `None` target: those that aim at a
/// pane, then those that aim at a window or a session.
fn untargeted() -> ([AgentRequest; 8], [AgentRequest; 12]) {
    let panes = [
        AgentRequest::SelectPane {
            pane: None,
            step: None,
        },
        AgentRequest::ResizePane {
            pane: None,
            direction: PaneDirection::Right,
            cells: 1,
        },
        AgentRequest::ScrollPane {
            pane: None,
            lines: 1,
        },
        AgentRequest::BreakPane {
            pane: None,
            focus: false,
        },
        AgentRequest::KillPane { pane: None },
        AgentRequest::JoinPane {
            pane: None,
            beside: 1,
            axis: SplitAxis::LeftRight,
            focus: false,
        },
        AgentRequest::SwapPane {
            pane: None,
            with: SwapWith::Next,
            focus: false,
        },
        highlight(None, None),
    ];
    let windows_and_sessions = [
        new_window_of(None, None),
        AgentRequest::SelectWindow { window: None },
        AgentRequest::ZoomPane { window: None },
        AgentRequest::KillWindow { window: None },
        AgentRequest::RenameWindow {
            window: None,
            name: "x".into(),
        },
        AgentRequest::KillSession { session: None },
        AgentRequest::RenameSession {
            session: None,
            name: "x".into(),
        },
        AgentRequest::SelectLayout {
            window: None,
            layout: LayoutStep::Next,
        },
        AgentRequest::RotateWindow {
            window: None,
            down: false,
        },
        AgentRequest::SetOption {
            session: None,
            name: "@x".into(),
            value: Some("1".into()),
        },
        message_to(None, "hi"),
        AgentRequest::DetachClient { session: None },
    ];
    (panes, windows_and_sessions)
}

#[tokio::test]
async fn targets_of_none_name_why_without_an_origin_pane() {
    let mut s = Scene::new(None).await;
    let (panes, windows_and_sessions) = untargeted();
    s.each_refused(panes.into_iter().chain(windows_and_sessions), NO_ORIGIN)
        .await;
    s.rig.settle().await;
    assert_eq!(s.rig.spawned.lock().unwrap().len(), 1, "nothing was run");
}

#[tokio::test]
async fn window_and_session_targets_after_the_origin_pane_closed_name_it() {
    let mut s = Scene::new(Some(0)).await;
    let mut cli = s.rig.connect(3, OUTBOX).await;
    s.rig
        .request(3, command(&["kill-pane", "-t", "%0"], None))
        .await;
    assert_eq!(result(&mut cli).await, None, "%0 was closed");
    let (_panes, windows_and_sessions) = untargeted();
    s.each_refused(windows_and_sessions, "can't find pane: %0")
        .await;
}

#[tokio::test]
async fn new_session_and_new_window_answer_once_started_with_real_ids() {
    let rig = Rig::start();
    let (_person, _first) = rig.create_with_pane().await;
    let mut agent_rx = agent(&rig, 2, Some(0), 0).await;
    let ask = |id, request| ClientMessage::AgentRequest { id, request };
    let release = rig.hold_next_spawn();
    let named = new_session_of(Some("a".into()), None, None);
    rig.request(2, ask(1, named)).await;
    rig.settle().await;
    assert_eq!(queued(&mut agent_rx), [], "answered while held");
    release.send(()).expect("the start is waiting");
    let made = AgentReply::SessionCreated {
        session: 1,
        window: 1,
        pane: 1,
    };
    assert_eq!(recv(&mut agent_rx).await, answered(1, Ok(made)));

    let mut cli = rig.connect(3, OUTBOX).await;
    let ids = "#{session_id} #{window_id} #{pane_id}";
    rig.request(3, command(&["list-panes", "-a", "-F", ids], None))
        .await;
    let listed = recv(&mut cli).await;
    let ServerMessage::CommandResult {
        error: None,
        output,
    } = &listed
    else {
        panic!("list-panes did not succeed: {listed:?}");
    };
    assert!(output.lines().any(|line| line == "$1 @1 %1"), "{output}");

    rig.request(2, ask(2, new_window_of(None, None))).await;
    let made = AgentReply::WindowCreated { window: 2, pane: 2 };
    assert_eq!(recv(&mut agent_rx).await, answered(2, Ok(made)));
    rig.fail_next_spawn();
    rig.request(2, ask(3, new_window_of(None, None))).await;
    let failed = recv(&mut agent_rx).await;
    let ServerMessage::AgentReply {
        id: 3,
        result: Err(why),
    } = &failed
    else {
        panic!("expected an error reply to request 3, got {failed:?}");
    };
    assert!(why.starts_with("%3 did not start: "), "{why}");
}

/// The scene under `remain-on-exit = "on"` and the `[agents]` lines
/// `agents`, with the processes of the person's `%0` and the agent's `%2`
/// exited.
fn dead_stage(agents: &str) -> Stage {
    let mut w = Stage::configured(&format!(
        "[options]\nremain-on-exit = \"on\"\n[agents]\n{agents}\n"
    ));
    for pane in [0, 2] {
        w.wire.state.handle(process_exit(PaneId(pane)));
    }
    w
}

#[test]
fn an_agent_respawns_its_own_dead_pane_once_the_start_runs() {
    let mut w = dead_stage("");
    let id = w.take_id();
    let request = respawn_of(2, false, None);
    w.wire
        .request(AGENT, ClientMessage::AgentRequest { id, request });
    assert_eq!(w.wire.queued(AGENT), [], "answered before the start");
    let before = w.wire.started();
    w.wire.state.start_queued_panes();
    assert_eq!(w.wire.started(), before + 1);
    assert_eq!(w.wire.queued(AGENT), [answered(id, Ok(AgentReply::Done))]);
    let denied = Err(format!("pane.respawn denied: {RESPAWN}"));
    assert_eq!(w.ask(respawn_of(0, false, None)), denied, "a person's pane");
    let mut allowed = dead_stage("allow = [\"pane.respawn\"]");
    assert_eq!(
        allowed.ask(respawn_of(0, false, None)),
        Ok(AgentReply::Done)
    );
}

#[test]
fn an_agents_kill_respawn_into_a_bad_cwd_is_an_error_and_stops_nothing() {
    let mut w = Stage::new("");
    let before = w.wire.started();
    let id = w.take_id();
    let request = respawn_of(2, true, Some("/srv".into()));
    w.wire
        .request(AGENT, ClientMessage::AgentRequest { id, request });
    assert_eq!(w.wire.queued(AGENT), [], "answered before the check");
    w.wire.state.handle(StateMsg::DirectoryChecked {
        pane: PaneId(2),
        id: 1,
        result: Err(SpawnError::Directory {
            dir: "/srv".into(),
            source: std::io::ErrorKind::NotFound.into(),
        }),
    });
    let why = "%2 was not respawned: cannot use the directory \"/srv\": entity not found";
    assert_eq!(w.wire.queued(AGENT), [answered(id, Err(why.to_owned()))]);
    w.wire.state.start_queued_panes();
    assert_eq!(w.wire.started(), before, "nothing was started");
    let rows = [0, 1, 2].map(|pane| (pane, false, None, None));
    assert_eq!(dead_rows(&mut w), rows);
}

/// Each pane's id, whether it is dead and how its process ended, as the
/// agent's `list-panes` gives them, in the order of the ids.
fn dead_rows(w: &mut Stage) -> Vec<(u32, bool, Option<i32>, Option<i32>)> {
    let scope = PanesOf::All;
    let Ok(AgentReply::Panes { panes }) = w.ask(AgentRequest::ListPanes { scope }) else {
        panic!("list-panes was not answered with panes");
    };
    let mut rows: Vec<_> = panes
        .iter()
        .map(|p| (p.id, p.dead, p.dead_status, p.dead_signal))
        .collect();
    rows.sort_unstable();
    rows
}

#[test]
fn listings_say_whether_a_pane_is_dead_and_how_its_process_ended() {
    let mut w = dead_stage("");
    let rows = [
        (0, true, Some(0), None),
        (1, false, None, None),
        (2, true, Some(0), None),
    ];
    assert_eq!(dead_rows(&mut w), rows);
    let killed = PaneEvent::Exited {
        pane: PaneId(1),
        exit: PaneExit::Signal(9),
    };
    w.wire.state.handle(StateMsg::Pane(killed));
    assert_eq!(dead_rows(&mut w)[1], (1, true, None, Some(9)));
}

#[test]
fn kill_server_answers_done_before_the_server_stops() {
    let mut w = Stage::new("allow = [\"server.kill\"]");
    let id = w.take_id();
    let request = AgentRequest::KillServer;
    let flow = w
        .wire
        .request(AGENT, ClientMessage::AgentRequest { id, request });
    assert_eq!(flow, Flow::Stop);
    let done = answered(id, Ok(AgentReply::Done));
    assert_eq!(w.wire.queued(AGENT), [done]);
}

#[test]
fn agent_strings_and_numbers_are_checked_at_the_boundary() {
    let long = "a".repeat(65);
    let bidi = "a\u{202e}b";
    let rel = || Some(PathBuf::from("rel"));
    let relative = || Err(RELATIVE.to_owned());
    let done = || Ok(AgentReply::Done);
    let made = AgentReply::SessionCreated {
        session: 2,
        window: 2,
        pane: 3,
    };
    let scroll = |lines| AgentRequest::ScrollPane {
        pane: Some(2),
        lines,
    };
    let rows = [
        (new_session_of(Some("a".repeat(64)), None, None), Ok(made)),
        (
            new_session_of(Some(long.clone()), None, None),
            Err(format!("invalid session name: \"{}…\"", "a".repeat(32))),
        ),
        (
            new_session_of(Some(bidi.into()), None, None),
            Err(format!("invalid session name: {bidi:?}")),
        ),
        (
            AgentRequest::RenameWindow {
                window: Some(1),
                name: String::new(),
            },
            Err("invalid window name: \"\"".to_owned()),
        ),
        (
            new_session_of(None, Some(Vec::new()), None),
            Err(SpawnError::EmptyCommand.to_string()),
        ),
        (new_session_of(None, None, rel()), relative()),
        (new_window_of(Some(1), rel()), relative()),
        (split_of(Some(1), rel()), relative()),
        (respawn_of(2, false, rel()), relative()),
        (scroll(i32::MIN), done()),
        (scroll(i32::MAX), done()),
        (
            AgentRequest::ResizePane {
                pane: Some(2),
                direction: PaneDirection::Left,
                cells: u16::MAX,
            },
            done(),
        ),
    ];
    for (request, expected) in rows {
        let sent = format!("{request:?}");
        let mut w = Stage::new("");
        let before = w.wire.started();
        let refused = expected.is_err();
        assert_eq!(w.ask(request), expected, "{sent}");
        if refused {
            assert_eq!(w.wire.started(), before, "nothing was started for {sent}");
        }
    }
}

#[test]
fn an_oversized_name_or_cwd_is_echoed_cut_short() {
    let huge = "\u{202e}".repeat(1024 * 1024);
    let cut = format!("{:?}", format!("{}…", "\u{202e}".repeat(32)));
    let far = || Some(PathBuf::from(&huge));
    let rows = [
        (
            new_session_of(Some(huge.clone()), None, None),
            format!("invalid session name: {cut}"),
        ),
        (
            AgentRequest::RenameSession {
                session: Some(1),
                name: huge.clone(),
            },
            format!("invalid session name: {cut}"),
        ),
        (
            AgentRequest::RenameWindow {
                window: Some(1),
                name: huge.clone(),
            },
            format!("invalid window name: {cut}"),
        ),
        (
            AgentRequest::SetOption {
                session: Some(1),
                name: huge.clone(),
                value: Some(huge.clone()),
            },
            format!("set-option cannot set {cut} (a user option is written @name)"),
        ),
        (
            new_session_of(None, None, far()),
            format!(
                "cwd {}… is relative: give an absolute directory",
                "\u{202e}".repeat(32)
            ),
        ),
    ];
    for (request, expected) in rows {
        let mut w = Stage::new("");
        let why = w.ask(request).expect_err("an oversized string is refused");
        assert!(why.len() < 512, "a {}-byte error", why.len());
        assert_eq!(why, expected);
    }
}

#[test]
fn an_agents_option_shows_to_the_person_until_it_is_unset() {
    let mut w = Stage::new("");
    let option = |value: Option<&str>| AgentRequest::SetOption {
        session: Some(1),
        name: "@x".into(),
        value: value.map(str::to_owned),
    };
    let tags = ["list-sessions", "-F", "#{session_id}#{@x}"];
    assert_eq!(w.ask(option(Some("!"))), Ok(AgentReply::Done));
    assert!(w.wire.command_line(PERSON, &tags).contains("$1!\n"));
    assert_eq!(w.ask(option(None)), Ok(AgentReply::Done));
    assert!(w.wire.command_line(PERSON, &tags).contains("$1\n"));
    let long = w.ask(option(Some(&"v".repeat(1025))));
    assert_eq!(
        long,
        Err("the value of @x is longer than 1024 bytes".into())
    );
}

/// A `DisplayMessage` request to the clients of `session`.
fn message_to(session: Option<u32>, text: &str) -> AgentRequest {
    AgentRequest::DisplayMessage {
        session,
        text: text.into(),
        kind: None,
        position: None,
        display_time_ms: None,
    }
}

/// A set-up where clients 1 and 3 are attached to `w`, client 4 to the
/// agent's session `$1`, and the agent may use `kind`.
fn crowd(kind: &str) -> Stage {
    let mut w = Stage::new(&format!("allow = [\"{kind}\"]"));
    w.wire.attach(3, "w");
    w.wire.attach(4, "$1");
    w
}

/// Whether the bottom row shown to client `n` is the line of the agent's
/// message `text`, which says first who sent it, cut at the row's width.
fn shows(w: &mut Stage, n: u64, text: &str) -> bool {
    let line = format!("From agent 0 test agent: {text}");
    let is_whole = w.wire.state.line_on(ClientId(n)).as_deref() == Some(&line);
    is_whole && matches!(w.wire.shown(n), (Some(row), None) if line.starts_with(row.trim_end()))
}

#[test]
fn display_message_reaches_every_client_of_the_session() {
    let mut w = crowd("client.message");
    assert_eq!(w.ask(message_to(Some(0), "hi")), Ok(AgentReply::Done));
    assert!(shows(&mut w, PERSON, "hi"), "client 1");
    assert!(shows(&mut w, 3, "hi"), "client 3");
    assert_eq!(w.wire.shown(4), (None, None), "client 4");
}

/// A `DisplayMessage` request that says how each thing about the message
/// `text` is shown: in a box at the bottom left until a key.
fn message_with_every_option(text: &str) -> AgentRequest {
    AgentRequest::DisplayMessage {
        session: Some(0),
        text: text.into(),
        kind: Some(MessageKind::Box),
        position: Some(MessagePosition::BottomLeft),
        display_time_ms: Some(0),
    }
}

#[test]
fn an_agent_chooses_how_one_message_is_shown() {
    let mut w = crowd("client.message");
    let text = "#{pane_id}";
    let done = Ok(AgentReply::Done);
    assert_eq!(w.ask(message_with_every_option(text)), done);
    let client = ClientId(PERSON);
    assert_eq!(w.wire.state.notices_on(client), [text], "in a box");
    let bottom_left = Rect {
        col: 0,
        row: 2,
        cols: 18,
        rows: 3,
    };
    assert_eq!(w.wire.state.notice_places(client), [bottom_left]);
    w.wire.request(PERSON, ClientMessage::Input(b"x".to_vec()));
    assert_eq!(w.wire.state.notices_on(client), [""; 0], "until a key");
    w.wire.shown(PERSON);
    assert_eq!(w.ask(message_to(Some(0), "hi")), done);
    assert!(shows(&mut w, PERSON, "hi"), "the next one is a line again");
}

/// A `DisplayMessage` request that shows `hi` as `kind` for
/// `display_time_ms`.
fn timed_message(kind: MessageKind, display_time_ms: u32) -> AgentRequest {
    AgentRequest::DisplayMessage {
        session: Some(0),
        text: "hi".into(),
        kind: Some(kind),
        position: None,
        display_time_ms: Some(display_time_ms),
    }
}

#[test]
fn an_agents_message_lasts_at_most_a_minute_or_until_a_key() {
    let mut w = crowd("client.message");
    for ms in [60_001, u32::MAX] {
        let refused = format!(
            "display_time must be at most 60000 ms, not {ms}; 0 keeps the message until a key"
        );
        assert_eq!(w.ask(timed_message(MessageKind::Box, ms)), Err(refused));
        assert_eq!(w.wire.shown(PERSON), (None, None), "nothing was shown");
    }
    w.wire
        .request(PERSON, ClientMessage::Resize(Size::new(80, 24)));
    let client = ClientId(PERSON);
    for (ms, count) in [(60_000, 1), (0, 2)] {
        let done = Ok(AgentReply::Done);
        assert_eq!(w.ask(timed_message(MessageKind::Box, ms)), done);
        assert_eq!(
            w.wire.state.notices_on(client),
            vec!["hi"; count],
            "{ms} ms"
        );
    }
}

#[test]
fn a_message_says_which_agent_sent_it_outside_the_agents_text() {
    let mut w = crowd("client.message");
    let done = Ok(AgentReply::Done);
    assert_eq!(w.ask(timed_message(MessageKind::Line, 750)), done);
    let (row, _) = w.wire.shown(PERSON);
    assert_eq!(row.as_deref(), Some("From agent 0 test ag"), "cut at 20");
    assert_eq!(w.ask(timed_message(MessageKind::Box, 750)), done);
    w.wire.state.render_dirty();
    let tops = w
        .wire
        .queued(PERSON)
        .into_iter()
        .filter_map(|msg| match msg {
            ServerMessage::Frame(update) => (2..SIZE.cols)
                .map(|col| cell_at(&update, 0, col).map(|cell| cell.ch))
                .collect::<Option<String>>(),
            _ => None,
        });
    let tops: Vec<String> = tops.collect();
    assert_eq!(tops, ["╭─ From agent 0 ─╮"]);
}

#[test]
fn an_agents_message_is_denied_whatever_it_overrides() {
    let mut w = Stage::new("");
    let denied = Err(format!("client.message denied: {MESSAGE}"));
    assert_eq!(w.ask(message_with_every_option("hi")), denied);
    w.assert_person_untouched();
}

#[test]
fn an_agents_message_is_shown_as_written() {
    let mut w = crowd("client.message");
    let text = "#{pane_id} #[fg=red]";
    assert_eq!(w.ask(message_to(Some(0), text)), Ok(AgentReply::Done));
    assert!(shows(&mut w, PERSON, text), "client 1");
}

#[test]
fn detach_client_detaches_every_client_of_the_session() {
    let mut w = crowd("client.detach");
    let detach = AgentRequest::DetachClient { session: Some(0) };
    assert_eq!(w.ask(detach), Ok(AgentReply::Done));
    w.wire.assert_detached_from("w", &[PERSON, 3]);
    assert_eq!(w.wire.shown(4), (None, None), "client 4");
}

#[test]
fn no_client_attached_is_a_clear_result() {
    let allowed = "allow = [\"client.message\", \"client.detach\"]";
    for toml in [allowed, ""] {
        let mut w = Stage::new(toml);
        for session in [1, 9] {
            let error = Err(format!("no client attached to ${session}"));
            assert_eq!(w.ask(message_to(Some(session), "hi")), error, "{toml:?}");
            let detach = AgentRequest::DetachClient {
                session: Some(session),
            };
            assert_eq!(w.ask(detach), error, "{toml:?}");
        }
    }
}

#[test]
fn message_text_is_bounded() {
    let mut w = crowd("client.message");
    let fits = "a".repeat(1024);
    assert_eq!(w.ask(message_to(Some(0), &fits)), Ok(AgentReply::Done));
    w.wire.shown(PERSON);
    let long = "a".repeat(1025);
    let error = Err("message is too long: 1025 bytes, at most 1024".to_owned());
    assert_eq!(w.ask(message_to(Some(0), &long)), error);
    assert_eq!(w.wire.shown(PERSON), (None, None), "nothing was shown");
}

#[test]
fn an_agent_highlights_its_own_pane() {
    let mut w = Stage::new("");
    assert_eq!(w.ask(highlight(Some(2), None)), Ok(AgentReply::Done));
    w.assert_person_untouched();
}

#[test]
fn an_agents_highlight_of_a_persons_pane_is_denied_until_listed() {
    let denied = Err(format!("pane.highlight denied: {HIGHLIGHT}"));
    let mut w = Stage::new("");
    assert_eq!(w.ask(highlight(Some(0), None)), denied);
    let mut allowed = Stage::new("allow = [\"pane.highlight\"]");
    assert_eq!(allowed.ask(highlight(Some(0), None)), Ok(AgentReply::Done));
}

#[test]
fn an_agents_highlight_without_a_target_is_its_origin_pane() {
    let denied = Err(format!("pane.highlight denied: {HIGHLIGHT}"));
    let mut w = Stage::new("");
    assert_eq!(w.ask(highlight(None, None)), denied);
}

#[test]
fn an_agents_highlight_of_a_missing_pane_is_denied_or_not_found() {
    let denied = Err(format!("pane.highlight denied: {HIGHLIGHT}"));
    let mut w = Stage::new("");
    assert_eq!(w.ask(highlight(Some(9), None)), denied);
    let mut allowed = Stage::new("allow = [\"pane.highlight\"]");
    let missing = Err("can't find pane: %9".to_string());
    assert_eq!(allowed.ask(highlight(Some(9), None)), missing);
}

#[test]
fn an_agents_highlight_time_is_bounded_on_the_wire() {
    let mut w = Stage::new("");
    let refused = Err("highlight time must be 100 to 10000 ms, not 50".to_string());
    assert_eq!(w.ask(highlight(Some(2), Some(50))), refused);
}

#[test]
fn an_agents_sixth_highlight_in_a_minute_is_refused_on_the_wire() {
    let mut w = Stage::new("");
    for _ in 0..5 {
        assert_eq!(w.ask(highlight(Some(2), None)), Ok(AgentReply::Done));
    }
    let refused =
        Err("pane.highlight denied: agents may highlight at most 5 panes a minute".to_string());
    assert_eq!(w.ask(highlight(Some(2), None)), refused);
}
