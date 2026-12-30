//! Agents on the wire: the seat a hello opens, the requests it may send and
//! the one reply each of them gets.

use flummux_protocol::{AgentReply, AgentRequest, HostColors, SplitAxis};

use super::wire::Wire;
use super::*;
use crate::command::{Actor, Command};
use crate::model::AgentId;

/// `[agents]` lines, the pane agent 0 types into under them (`%1` its own,
/// `%0` a person's), and the output cursor its reply carries there: the
/// pane's, only where the agent may read the pane outright.
pub(super) const CURSOR_ROWS: [(&str, u32, Option<u64>); 5] = [
    ("", 1, Some(0)),
    ("deny = [\"pane.read\"]", 1, None),
    ("request = [\"pane.read\"]", 1, None),
    ("input = \"any\"", 0, None),
    ("input = \"any\"\nallow = [\"pane.read\"]", 0, Some(0)),
];

/// What a person gets for a hello from a connection that is attached.
const ATTACHED: &str = "a client attached to a session cannot become an agent";
/// What an agent gets for a request meant for a person.
const AGENT_ONLY: &str = "an agent connection sends only agent requests";

/// What an agent started outside any pane is told when it names no target.
pub(super) const NO_ORIGIN: &str = "no target pane: this agent was not started inside a pane";
/// What an agent is told when it may not read a pane.
pub(super) const NOT_YOURS: &str = "pane.read denied: agents may not read a pane they did not create \
     unless allowed in [agents] allow";
/// What an agent with 32 replies waiting is told for any request but
/// `Cancel`.
pub(super) const FULL: &str = "too many requests waiting for a reply, at most 32 at once: \
                               cancel one or wait for one to be answered";

/// An agent's hello, from a bridge started in `origin` by an MCP client
/// called `name`.
pub(super) fn hello(origin: Option<u32>, name: Option<&str>) -> ClientMessage {
    ClientMessage::AgentHello {
        origin_pane: origin,
        name: name.map(str::to_owned),
    }
}

/// Request `id`: split `pane` left/right with the default command.
pub(super) fn split(id: u64, pane: Option<u32>, focus: bool) -> ClientMessage {
    ClientMessage::AgentRequest {
        id,
        request: AgentRequest::SplitPane {
            pane,
            axis: SplitAxis::LeftRight,
            command: None,
            cwd: None,
            focus,
        },
    }
}

/// The reply to request `id`.
pub(super) fn reply(id: u64, result: Result<AgentReply, String>) -> ServerMessage {
    ServerMessage::AgentReply { id, result }
}

/// The reply to request `id` when it made pane `pane`.
pub(super) fn created(id: u64, pane: u32) -> ServerMessage {
    reply(id, Ok(AgentReply::PaneCreated { pane }))
}

/// Connects client `n` and has it say hello, checking it is welcomed as
/// agent `agent`.
pub(super) async fn agent(rig: &Rig, n: u64, origin: Option<u32>, agent: u64) -> OutboxReceiver {
    let mut rx = rig.connect(n, OUTBOX).await;
    rig.request(n, hello(origin, Some("test agent"))).await;
    assert_eq!(recv(&mut rx).await, ServerMessage::AgentWelcome { agent });
    rx
}

/// Client 1, a person attached to session `w`, whose `%0` has started, and
/// client 2, agent 0.
pub(super) struct Scene {
    pub(super) rig: Rig,
    /// Client 1's outbox.
    person: OutboxReceiver,
    /// Client 2's outbox.
    pub(super) agent: OutboxReceiver,
    /// `%0`'s writer end, kept so the pane stays as it is.
    _first: FakePane,
}

impl Scene {
    /// Sets the scene, with the agent started in `origin`. The next start
    /// the fake is asked for is the agent's own.
    pub(super) async fn new(origin: Option<u32>) -> Scene {
        let rig = Rig::start();
        let (mut person, first) = rig.create_with_pane().await;
        let agent = agent(&rig, 2, origin, 0).await;
        assert_eq!(recv(&mut person).await, focus_asked());
        Scene {
            rig,
            person,
            agent,
            _first: first,
        }
    }

    /// The scene with the agent started in `%0`, once it has asked as
    /// request 5 to split `%0` and the new pane's start is held until the
    /// returned sender sends or drops.
    async fn held_split() -> (Scene, std::sync::mpsc::Sender<()>) {
        let s = Scene::new(Some(0)).await;
        let release = s.rig.hold_next_spawn();
        s.rig.request(2, split(5, None, false)).await;
        (s, release)
    }

    /// Sends `msg` from the agent and returns the next message it is sent.
    pub(super) async fn ask(&mut self, msg: ClientMessage) -> ServerMessage {
        self.rig.request(2, msg).await;
        recv(&mut self.agent).await
    }

    /// Sends each of `requests` from the agent, as requests 1, 2 and so on,
    /// and asserts that each is answered with `error`.
    pub(super) async fn each_refused(
        &mut self,
        requests: impl IntoIterator<Item = AgentRequest>,
        error: &str,
    ) {
        for (id, request) in (1..).zip(requests) {
            let sent = format!("{request:?}");
            let answer = self.ask(ClientMessage::AgentRequest { id, request }).await;
            assert_eq!(answer, reply(id, Err(error.into())), "{sent}");
        }
    }

    /// Asserts that the agent is sent nothing more once the state task has
    /// handled everything so far.
    async fn agent_told_nothing(&mut self, why: &str) {
        self.rig.settle().await;
        assert_eq!(queued(&mut self.agent), [], "{why}");
    }
}

#[tokio::test]
async fn hello_allots_fresh_ids_counted_up() {
    let rig = Rig::start();
    let _first = agent(&rig, 2, None, 0).await;
    let _second = agent(&rig, 3, None, 1).await;
    let client = ClientId(2);
    rig.send(StateMsg::ClientGone { client }).await;
    let _third = agent(&rig, 4, None, 2).await;
}

#[tokio::test]
async fn split_is_answered_once_the_pane_has_started() {
    let (mut s, release) = Scene::held_split().await;
    s.agent_told_nothing("answered while held").await;
    release.send(()).expect("the start is waiting");
    assert_eq!(recv(&mut s.agent).await, created(5, 1));
    s.agent_told_nothing("an agent gets no frames").await;
    border_drawn(&mut s.person).await;
}

#[tokio::test]
async fn failed_start_is_an_error_reply() {
    let mut s = Scene::new(Some(0)).await;
    s.rig.fail_next_spawn();
    let answer = s.ask(split(5, None, false)).await;
    let ServerMessage::AgentReply {
        id: 5,
        result: Err(why),
    } = &answer
    else {
        panic!("expected an error reply to request 5, got {answer:?}");
    };
    assert!(why.starts_with("%1 did not start: "), "{why}");
}

#[tokio::test]
async fn split_without_an_origin_pane_names_the_reason() {
    for origin in [None, Some(99)] {
        let mut s = Scene::new(origin).await;
        let answer = s.ask(split(5, None, false)).await;
        assert_eq!(answer, reply(5, Err(NO_ORIGIN.into())), "{origin:?}");
        s.rig.settle().await;
        assert_eq!(s.rig.spawned.lock().unwrap().len(), 1, "{origin:?}");
    }
}

#[tokio::test]
async fn a_target_after_the_origin_pane_closed_names_it() {
    let rig = Rig::start();
    let (_person, _first) = rig.create_with_pane().await;
    let mut cli = rig.connect(3, OUTBOX).await;
    rig.request(3, command(&["split-window"], Some(0))).await;
    assert_eq!(result(&mut cli).await, None, "%1 started");
    let _second = rig.pane(PaneId(1)).await;
    let mut agent_rx = agent(&rig, 2, Some(1), 0).await;
    rig.request(3, command(&["kill-pane", "-t", "%1"], None))
        .await;
    assert_eq!(result(&mut cli).await, None, "%1 was closed");
    rig.request(2, split(5, None, false)).await;
    let gone = "can't find pane: %1".to_owned();
    assert_eq!(recv(&mut agent_rx).await, reply(5, Err(gone)));
    rig.settle().await;
    assert_eq!(rig.spawned.lock().unwrap().len(), 2, "no pane after %1");
}

#[tokio::test]
async fn split_of_a_missing_pane_is_an_error_reply() {
    let mut s = Scene::new(None).await;
    let missing = "can't find pane: %99".to_owned();
    assert_eq!(
        s.ask(split(6, Some(99), false)).await,
        reply(6, Err(missing))
    );
    assert_eq!(s.ask(split(7, Some(0), false)).await, created(7, 1));
}

#[tokio::test]
async fn a_focusing_split_is_denied_by_policy() {
    let mut s = Scene::new(Some(0)).await;
    let denied = "pane.focus denied: agents may not move a human's focus unless allowed in \
                  [agents] allow";
    assert_eq!(
        s.ask(split(8, Some(0), true)).await,
        reply(8, Err(denied.into()))
    );
}

#[tokio::test]
async fn request_before_hello_is_an_error_reply() {
    let rig = Rig::start();
    let (_person, _first) = rig.create_with_pane().await;
    let mut stranger = rig.connect_with(2, split(9, Some(0), false)).await;
    let refused = "not an agent: send AgentHello first".to_owned();
    assert_eq!(recv(&mut stranger).await, reply(9, Err(refused)));
    rig.settle().await;
    assert_eq!(rig.spawned.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn second_hello_is_refused_and_changes_nothing() {
    let mut s = Scene::new(Some(0)).await;
    let message = "this connection is already an agent".to_owned();
    let again = hello(None, Some("another name"));
    assert_eq!(s.ask(again).await, ServerMessage::Error { message });
    // The seat keeps its origin pane, and no agent id was used up.
    assert_eq!(s.ask(split(1, None, false)).await, created(1, 1));
    let _next = agent(&s.rig, 3, None, 1).await;
}

#[tokio::test]
async fn hello_from_an_attached_client_is_refused() {
    let rig = Rig::start();
    let mut person = rig.create(1).await;
    rig.request(1, hello(Some(0), None)).await;
    let message = ATTACHED.to_owned();
    assert_eq!(recv(&mut person).await, ServerMessage::Error { message });
    shows_output(&rig, &mut person).await;
}

#[tokio::test]
async fn human_requests_from_an_agent_are_refused() {
    let rig = Rig::start();
    let mut person = rig.create_detached(1).await;
    let mut agent_rx = agent(&rig, 2, Some(0), 0).await;
    let human_requests = [
        new_session(true),
        attach_session("w", SIZE),
        ClientMessage::Input(b"x".to_vec()),
        ClientMessage::Resize(SIZE),
        ClientMessage::HostColors(HostColors::default()),
        command(&["split-window"], None),
    ];
    for msg in human_requests {
        let sent = format!("{msg:?}");
        rig.request(2, msg).await;
        let message = AGENT_ONLY.to_owned();
        let answer = recv(&mut agent_rx).await;
        assert_eq!(answer, ServerMessage::Error { message }, "{sent}");
    }
    attaches_to_the_one_pane(&rig, &mut person).await;
    assert_eq!(queued(&mut agent_rx), [], "an agent gets no frames");
}

#[tokio::test]
async fn agent_gone_while_its_reply_is_owed() {
    let (mut s, release) = Scene::held_split().await;
    let client = ClientId(2);
    s.rig.send(StateMsg::ClientGone { client }).await;
    s.rig.settle().await;
    release.send(()).expect("the start is waiting");
    split_went_ahead(&s.rig, &mut s.person).await;
}

/// Asserts that the state task carried on after `%0`'s split: `%1` started,
/// `person` is drawn both panes, and a command-line client 3 can aim at
/// `%1`.
async fn split_went_ahead(rig: &Rig, person: &mut OutboxReceiver) {
    let _second = rig.pane(PaneId(1)).await;
    border_drawn(person).await;
    let mut cli = rig.connect(3, OUTBOX).await;
    rig.request(3, command(&["display-message", "m"], Some(1)))
        .await;
    assert_eq!(result(&mut cli).await, None, "%1 is there to aim at");
}

#[tokio::test]
async fn agent_whose_outbox_is_full_when_its_reply_is_due_is_dropped() {
    let rig = Rig::start();
    let (mut person, _first) = rig.create_with_pane().await;
    let mut agent_rx = rig.connect(2, 1).await;
    rig.request(2, hello(Some(0), None)).await;
    assert_eq!(recv(&mut person).await, focus_asked());
    let release = rig.hold_next_spawn();
    rig.request(2, split(5, None, false)).await;
    rig.settle().await;
    release.send(()).expect("the start is waiting");
    split_went_ahead(&rig, &mut person).await;
    let welcome = ServerMessage::AgentWelcome { agent: 0 };
    assert_eq!(recv(&mut agent_rx).await, welcome, "it took the one slot");
    let end = timeout(GUARD, agent_rx.recv())
        .await
        .expect("outbox closes");
    assert_eq!(end, None, "dropped rather than left waiting for request 5");
    let _next = agent(&rig, 4, None, 1).await;
}

#[tokio::test]
async fn a_connected_agent_keeps_the_server_alive() {
    let rig = Rig::start();
    let _agent_rx = agent(&rig, 2, None, 0).await;
    rig.settle().await;
    assert!(!rig.task.is_finished(), "an agent keeps the server up");
    rig.ends_once_gone(2).await;
}

#[test]
fn wire_created_pane_is_owned_by_its_agent() {
    let mut wire = Wire::connect(test_config(), INPUT_BACKLOG, 3);
    wire.request(1, new_session(false));
    wire.request(2, hello(None, Some("a")));
    wire.request(3, hello(None, Some("b")));
    wire.request(2, split(1, Some(0), false));
    wire.state.start_queued_panes();
    let welcome = |agent| ServerMessage::AgentWelcome { agent };
    assert_eq!(wire.queued(2), [welcome(0), created(1, 1)]);
    assert_eq!(wire.queued(3), [welcome(1)]);
    let state = &mut wire.state;

    let a = Actor::Agent {
        id: AgentId(0),
        origin_pane: None,
    };
    let b = Actor::Agent {
        id: AgentId(1),
        origin_pane: None,
    };
    let scroll = |pane| Command::ScrollPane {
        pane: PaneId(pane),
        lines: 1,
    };
    assert!(state.dispatch(&a, scroll(1)).is_ok());
    let theirs = state.dispatch(&b, scroll(1)).unwrap_err().to_string();
    assert_eq!(
        theirs,
        "pane.scroll denied: agents may not change a pane they did not create unless allowed in \
         [agents] allow"
    );
    // A person's pane, and a pane that does not exist, read the same.
    assert_eq!(
        state.dispatch(&a, scroll(0)).unwrap_err().to_string(),
        theirs
    );
    assert_eq!(
        state.dispatch(&a, scroll(99)).unwrap_err().to_string(),
        theirs
    );

    let client = ClientId(2);
    state.handle(StateMsg::ClientGone { client });
    assert!(
        state.dispatch(&a, scroll(1)).is_ok(),
        "the pane stays owned"
    );
    assert!(state.dispatch(&b, scroll(1)).is_err());
}
