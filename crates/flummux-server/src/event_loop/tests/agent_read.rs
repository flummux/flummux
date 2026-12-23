//! What an agent reads, mapped in `agent/read.rs`, through the wire path: a
//! request from an agent connection, answered by the state.

use flummux_protocol::{
    AgentReply, AgentRequest, PaneInfo, PanesOf, SessionInfo, WindowInfo, WindowsOf,
};

use super::agent::split;
use super::wire::Wire;
use super::*;

/// What a capture of a pane the agent may not read is refused with.
const NOT_YOURS: &str = "pane.read denied: agents may not read a pane they did not create \
                         unless allowed in [agents] allow";
/// What an agent started outside any pane is told when it names no target.
const NO_ORIGIN: &str = "no target pane: this agent was not started inside a pane";
/// The person's client.
const PERSON: u64 = 1;
/// The agent's client, agent 0.
const AGENT: u64 = 2;
/// A command-line client.
const SHELL: u64 = 3;
/// A client that is not yet an agent.
const OUTSIDER: u64 = 4;

/// A state run step by step with client 1, a person whose session `w` holds
/// `%0`, titled `build`, and client 2, agent 0, started in `%0`, which has
/// split it to make `%1`. Every pane runs `vim`. Client 3 is a command line
/// and client 4 is connected but has not said hello.
struct Shelf {
    wire: Wire,
    /// The id of the next request.
    next_id: u64,
}

impl Shelf {
    /// Sets the scene under the `[agents]` lines `agents`, within `limits`.
    fn new(agents: &str, limits: Limits) -> Shelf {
        let mut wire = Wire::with_agents(agents, INPUT_BACKLOG, 4).within(limits);
        wire.request(PERSON, new_session(false));
        wire.state.pane_output(PaneId(0), b"\x1b]2;build\x07");
        wire.run_in_every_pane("vim");
        let mut shelf = Shelf { wire, next_id: 1 };
        shelf.agent(AGENT, Some(0));
        shelf.split(0);
        shelf
    }

    /// The scene with the default policy and limits.
    fn standard() -> Shelf {
        Shelf::new("", Limits::default())
    }

    /// Has agent 0 split `pane`, and the new pane start.
    fn split(&mut self, pane: u32) {
        let id = self.take_id();
        self.wire.request(AGENT, split(id, Some(pane), false));
        self.wire.state.start_queued_panes();
        self.wire.queued(AGENT);
    }

    /// Has `client` say hello from `origin`, and takes its welcome.
    fn agent(&mut self, client: u64, origin: Option<u32>) {
        self.wire.hello(client, origin);
        self.wire.queued(client);
    }

    /// The id of the next request, counted as sent.
    fn take_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// Has `client` send `request` and returns its reply.
    fn ask(&mut self, client: u64, request: AgentRequest) -> Result<AgentReply, String> {
        let id = self.take_id();
        self.wire.ask(client, id, request)
    }

    fn panes(&mut self, client: u64, scope: PanesOf) -> Vec<PaneInfo> {
        match self.ask(client, AgentRequest::ListPanes { scope }) {
            Ok(AgentReply::Panes { panes }) => panes,
            other => panic!("panes: {other:?}"),
        }
    }

    /// The text of the capture `request` asks for.
    fn captured(&mut self, request: AgentRequest) -> String {
        match self.ask(AGENT, request) {
            Ok(AgentReply::Captured { text }) => text,
            other => panic!("a capture: {other:?}"),
        }
    }

    /// What a shell in no pane prints for `line`.
    fn printed(&mut self, line: &[&str]) -> String {
        self.wire.command_line(SHELL, line)
    }

    /// Has the person close `pane`.
    fn kill(&mut self, pane: u32) {
        self.wire.close(PERSON, pane);
    }
}

fn capture(pane: Option<u32>, start: Option<i32>, end: Option<i32>, styles: bool) -> AgentRequest {
    AgentRequest::CapturePane {
        pane,
        start,
        end,
        styles,
    }
}

fn list_windows(scope: WindowsOf) -> AgentRequest {
    AgentRequest::ListWindows { scope }
}

fn list_panes(scope: PanesOf) -> AgentRequest {
    AgentRequest::ListPanes { scope }
}

/// The three listings, each of everything.
fn the_listings() -> [AgentRequest; 3] {
    [
        AgentRequest::ListSessions,
        list_windows(WindowsOf::All),
        list_panes(PanesOf::All),
    ]
}

#[test]
fn an_agent_lists_every_session_window_and_pane() {
    let mut w = Shelf::standard();
    let sessions = w.ask(AGENT, AgentRequest::ListSessions);
    let session = SessionInfo {
        id: 0,
        name: "w".into(),
        windows: 1,
        attached: 0,
    };
    assert_eq!(
        sessions,
        Ok(AgentReply::Sessions {
            sessions: vec![session]
        })
    );
    let windows = match w.ask(AGENT, list_windows(WindowsOf::All)) {
        Ok(AgentReply::Windows { windows }) => windows,
        other => panic!("windows: {other:?}"),
    };
    let [WindowInfo { panes: 2, .. }] = windows.as_slice() else {
        panic!("one window of two panes: {windows:?}");
    };

    let panes = w.panes(AGENT, PanesOf::All);
    let shown: Vec<_> = panes
        .iter()
        .map(|p| {
            let label = p.agent_label.as_deref();
            (p.id, p.title.as_str(), p.command.as_deref(), p.agent, label)
        })
        .collect();
    assert_eq!(
        shown,
        [
            (0, "build", Some("vim"), None, None),
            (1, "", Some("vim"), Some(0), Some("test agent")),
        ]
    );

    w.wire.state.handle(StateMsg::ClientGone {
        client: ClientId(AGENT),
    });
    w.agent(OUTSIDER, None);
    let after = w.panes(OUTSIDER, PanesOf::All);
    assert_eq!(
        after
            .iter()
            .map(|p| (p.agent, p.agent_label.clone()))
            .collect::<Vec<_>>(),
        [(None, None), (Some(0), None)]
    );
}

#[test]
fn an_agents_listing_reads_no_directory() {
    let mut w = Shelf::standard();
    let panes = w.panes(AGENT, PanesOf::All);
    assert!(panes.iter().all(|p| p.command.as_deref() == Some("vim")));
    assert_eq!(w.wire.foreground.directory_lookups(), 0);
}

#[test]
fn listings_default_to_what_holds_the_agents_pane() {
    let mut w = Shelf::standard();
    let by = |w: &mut Shelf, implicit, explicit| {
        let (implicit, explicit) = (w.ask(AGENT, implicit), w.ask(AGENT, explicit));
        assert!(implicit.is_ok(), "{implicit:?}");
        assert_eq!(implicit, explicit);
    };
    by(
        &mut w,
        list_windows(WindowsOf::Session(None)),
        list_windows(WindowsOf::Session(Some(0))),
    );
    by(
        &mut w,
        list_panes(PanesOf::Window(None)),
        list_panes(PanesOf::Window(Some(0))),
    );
    by(
        &mut w,
        list_panes(PanesOf::Session(None)),
        list_panes(PanesOf::Session(Some(0))),
    );
}

#[test]
fn capture_reads_the_agents_own_pane() {
    let mut w = Shelf::standard();
    let lines: Vec<_> = (0..30).map(|n| format!("l{n}")).collect();
    let mut shown = lines.join("\r\n").into_bytes();
    shown.extend_from_slice(b"\r\n\x1b[31mred\x1b[0m");
    w.wire.state.pane_output(PaneId(1), &shown);

    let screen = w.captured(capture(Some(1), Some(0), None, false));
    assert_eq!(screen, w.printed(&["capture-pane", "-p", "-t", "%1"]));
    assert!(screen.ends_with("red\n"), "{screen:?}");
    let history = w.captured(capture(Some(1), None, None, false));
    assert!(history.starts_with("l0\n"), "{history:?}");
    assert_eq!(
        history,
        w.printed(&["capture-pane", "-p", "-S", "-", "-t", "%1"])
    );
    let one = w.captured(capture(Some(1), Some(-1), Some(-1), false));
    assert_eq!(one.lines().count(), 1, "{one:?}");
    let styled = w.captured(capture(Some(1), Some(0), None, true));
    assert!(styled.contains("\x1b[0;38;5;1mred\x1b[0m"), "{styled:?}");
}

#[test]
fn capture_of_another_pane_is_denied_unless_allowed() {
    let mut w = Shelf::standard();
    w.split(1);
    w.kill(2);
    for pane in [0, 99, 2] {
        let refused = w.ask(AGENT, capture(Some(pane), Some(0), None, false));
        assert_eq!(refused, Err(NOT_YOURS.to_owned()), "%{pane}");
    }

    let mut w = Shelf::new("allow = [\"pane.read\"]", Limits::default());
    let read = w.ask(AGENT, capture(Some(0), Some(0), None, false));
    assert!(matches!(read, Ok(AgentReply::Captured { .. })), "{read:?}");
}

#[test]
fn deny_tightens_listing_on_the_wire() {
    let mut w = Shelf::new("deny = [\"server.list\"]", Limits::default());
    for request in the_listings() {
        let sent = format!("{request:?}");
        let Err(denied) = w.ask(AGENT, request) else {
            panic!("{sent} was allowed");
        };
        assert!(denied.starts_with("server.list denied: "), "{denied}");
    }
}

#[test]
fn reads_without_a_usable_target_name_why() {
    let mut w = Shelf::standard();
    w.agent(OUTSIDER, None);
    let unaimed = [
        capture(None, Some(0), None, false),
        list_windows(WindowsOf::Session(None)),
        list_panes(PanesOf::Window(None)),
    ];
    for request in unaimed {
        let sent = format!("{request:?}");
        assert_eq!(
            w.ask(OUTSIDER, request),
            Err(NO_ORIGIN.to_owned()),
            "{sent}"
        );
    }

    w.kill(0);
    let gone = w.ask(AGENT, capture(None, Some(0), None, false));
    assert_eq!(gone, Err("can't find pane: %0".to_owned()));
    for request in [
        list_windows(WindowsOf::Session(None)),
        list_panes(PanesOf::Session(None)),
        list_panes(PanesOf::Window(None)),
    ] {
        let sent = format!("{request:?}");
        assert_eq!(w.ask(AGENT, request), gone, "{sent}");
    }
    let window = w.ask(AGENT, list_panes(PanesOf::Window(Some(99))));
    assert_eq!(window, Err("can't find window: @99".to_owned()));
    let session = w.ask(AGENT, list_windows(WindowsOf::Session(Some(9))));
    assert_eq!(session, Err("can't find session: $9".to_owned()));
}

#[test]
fn hidden_characters_in_a_title_or_command_reach_an_agent_marked() {
    let mut w = Shelf::standard();
    let set = "a\u{7f}b\u{85}c\u{9b}d\u{202e}e\u{2066}f\u{200b}g\u{feff}h — ✳";
    let mut osc = b"\x1b]2;".to_vec();
    osc.extend_from_slice(set.as_bytes());
    osc.push(0x07);
    w.wire.state.pane_output(PaneId(0), &osc);
    w.wire
        .run_in_every_pane("\u{1b}[31m\nvi\u{7f}m\u{9b}\u{202e}");

    let panes = w.panes(AGENT, PanesOf::All);
    let row = |p: &PaneInfo| (p.id, p.title.clone(), p.command.clone());
    let named = "\u{FFFD}[31m\u{FFFD}vi\u{FFFD}m\u{FFFD}\u{FFFD}";
    let expected = (
        0,
        "a\u{FFFD}b\u{FFFD}c\u{FFFD}d\u{FFFD}e\u{FFFD}f\u{FFFD}g\u{FFFD}h — ✳".to_owned(),
        Some(named.to_owned()),
    );
    assert_eq!(panes.iter().map(row).next(), Some(expected));

    let printed = w.printed(&[
        "list-panes",
        "-t",
        "@0",
        "-F",
        "#{pane_title}|#{pane_current_command}",
    ]);
    let title = "a\\177b\\302\\205c\\302\\233d\u{202e}e\u{2066}f\u{200b}g\u{feff}h — ✳";
    let command = "\\033[31m\\012vi\\177m\\302\\233\u{202e}";
    assert_eq!(
        printed.lines().next(),
        Some(format!("{title}|{command}").as_str())
    );
}

/// The scene with the default policy, within `limits`.
fn limited(limits: Limits) -> Shelf {
    Shelf::new("", limits)
}

#[test]
fn reads_past_their_bounds_are_refused_whole() {
    let rows = Limits {
        listing_rows: 1,
        ..Limits::default()
    };
    let mut w = limited(rows);
    let panes = w.ask(AGENT, list_panes(PanesOf::All));
    let long = "listing too long: more than 1 rows";
    assert_eq!(panes, Err(format!("{long}; list less with target")));
    w.wire.request(PERSON, new_detached("x"));
    assert_eq!(
        w.ask(AGENT, AgentRequest::ListSessions),
        Err(long.to_owned())
    );

    let cells = Limits {
        capture_cells: 1,
        ..Limits::default()
    };
    let refused = limited(cells).ask(AGENT, capture(Some(1), Some(0), None, false));
    let Err(refused) = refused else {
        panic!("a capture past the cell bound was answered");
    };
    assert!(refused.starts_with("capture too large: "), "{refused}");
    assert!(
        refused.ends_with("choose fewer lines with start and end"),
        "{refused}"
    );

    let bytes = Limits {
        output_bytes: 10,
        ..Limits::default()
    };
    let mut w = limited(bytes);
    w.wire.state.pane_output(PaneId(1), b"hello world");
    let refused = w.ask(AGENT, capture(Some(1), Some(0), None, false));
    let text =
        "capture too large: more than 10 bytes of text; choose fewer lines with start and end";
    assert_eq!(refused, Err(text.to_owned()));
}

/// An agent's hello from a bridge started in `origin`.
fn hello_from(origin: Option<u32>) -> ClientMessage {
    ClientMessage::AgentHello {
        origin_pane: origin,
        name: None,
    }
}

/// Connects client `n` through a real outbox and has it say hello from
/// `origin`, welcomed as agent `agent`.
async fn real_agent(rig: &Rig, n: u64, origin: Option<u32>, agent: u64) -> OutboxReceiver {
    let mut rx = rig.connect_real(n, OUTBOX).await;
    rig.request(n, hello_from(origin)).await;
    assert_eq!(recv(&mut rx).await, ServerMessage::AgentWelcome { agent });
    rx
}

/// Has client `n` send request `id`, asking for `request`, and checks the
/// reply is `result`.
async fn replied(
    rig: &Rig,
    rx: &mut OutboxReceiver,
    n: u64,
    (id, request): (u64, AgentRequest),
    result: Result<AgentReply, String>,
) {
    rig.request(n, ClientMessage::AgentRequest { id, request })
        .await;
    assert_eq!(recv(rx).await, ServerMessage::AgentReply { id, result });
}

#[tokio::test]
async fn every_reply_to_an_agent_read_settles_it() {
    let (rig, _viewer) = Rig::with_viewer().await;
    let mut agent = real_agent(&rig, 2, Some(0), 0).await;
    let session = SessionInfo {
        id: 0,
        name: "w".into(),
        windows: 1,
        attached: 1,
    };
    let sessions = Ok(AgentReply::Sessions {
        sessions: vec![session],
    });
    let listing = (1, AgentRequest::ListSessions);
    replied(&rig, &mut agent, 2, listing, sessions).await;
    assert_eq!(agent.answers_settled(), 1, "a listing");
    let denied = (2, capture(Some(0), Some(0), None, false));
    replied(&rig, &mut agent, 2, denied, Err(NOT_YOURS.to_owned())).await;
    assert_eq!(agent.answers_settled(), 2, "a denial");
    let missing = (3, list_panes(PanesOf::Window(Some(99))));
    let gone = Err("can't find window: @99".to_owned());
    replied(&rig, &mut agent, 2, missing, gone).await;
    assert_eq!(agent.answers_settled(), 3, "a missing target");
    rig.request(2, split(4, Some(0), false)).await;
    let created = ServerMessage::AgentReply {
        id: 4,
        result: Ok(AgentReply::PaneCreated { pane: 1 }),
    };
    assert_eq!(recv(&mut agent).await, created);
    assert_eq!(agent.answers_settled(), 3, "a split is not counted");

    let mut outside = real_agent(&rig, 3, None, 1).await;
    let unaimed = (1, capture(None, Some(0), None, false));
    replied(&rig, &mut outside, 3, unaimed, Err(NO_ORIGIN.to_owned())).await;
    assert_eq!(outside.answers_settled(), 1, "no origin pane");

    let mut stranger = rig.connect_real(4, OUTBOX).await;
    let early = (1, AgentRequest::ListSessions);
    let not_agent = Err("not an agent: send AgentHello first".to_owned());
    replied(&rig, &mut stranger, 4, early, not_agent).await;
    assert_eq!(stranger.answers_settled(), 1, "not an agent");

    let mut full = rig.connect_real(5, 1).await;
    rig.request(5, hello_from(None)).await;
    let request = ClientMessage::AgentRequest {
        id: 1,
        request: AgentRequest::ListSessions,
    };
    rig.request(5, request).await;
    rig.settle().await;
    assert_eq!(full.answers_settled(), 1, "refused by a full outbox");
    let welcome = ServerMessage::AgentWelcome { agent: 2 };
    assert_eq!(recv(&mut full).await, welcome, "it took the one slot");
    let end = timeout(GUARD, full.recv()).await.expect("outbox closes");
    assert_eq!(end, None, "dropped rather than left waiting");
}
