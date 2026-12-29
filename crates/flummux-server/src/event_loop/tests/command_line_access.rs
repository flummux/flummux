//! Whose command line the server runs: `[agents] command-line` refuses one
//! from an agent's process, which the server tells by its pid, session and
//! parents, and never one from a person's.

use super::agent::{hello, split};
use super::reload::loaded;
use super::wire::Wire;
use super::*;
use crate::model::AgentId;
use crate::peer::Lineage;
use crate::policy::CommandLineRefused;
use crate::state::AgentEvent;
use crate::testing::{capture_info, config_from, fixed_pid, outsider};

/// The person's client.
const PERSON: u64 = 1;
/// The program of `%0`, the person's pane.
const P0: u32 = fixed_pid(PaneId(0));
/// The program of `%1`, the agent's pane in a [`Scene::new`].
const P1: u32 = fixed_pid(PaneId(1));
/// The agent a person started as a job of the shell in `%0`.
const HOST: u32 = 800;

/// What a process of agent 0 is told.
const AGENTS: &str = "command line refused: this process belongs to agent 0; \
                      use the flummux MCP tools ([agents] command-line = \"deny\")";
/// What a process that cannot be placed is told.
const UNKNOWN: &str = "command line refused: cannot tell whether an agent's process sent this \
                       ([agents] command-line = \"deny\")";
/// What is logged for each refusal.
const LOGGED: &str = "agent command line refused";

/// What a process in the agent's pane `pane` is told.
fn in_pane(pane: u32) -> String {
    format!(
        "command line refused: this process belongs to an agent's pane (%{pane}); \
         use the flummux MCP tools ([agents] command-line = \"deny\")"
    )
}

/// The answer to a command that printed `output`.
fn ran(output: &str) -> ServerMessage {
    ServerMessage::CommandResult {
        error: None,
        output: output.into(),
    }
}

/// The answer to a command refused with `error`.
fn refused(error: &str) -> ServerMessage {
    ServerMessage::CommandResult {
        error: Some(error.into()),
        output: String::new(),
    }
}

/// The process `pids` begins with, in `session`, under the pane program
/// `child`.
fn process(pids: &[u32], session: u32, child: Option<u32>) -> Lineage {
    Lineage {
        pids: pids.to_vec(),
        session: Some(session),
        child,
        root: child,
    }
}

/// The program of a pane.
fn program(pid: u32) -> Lineage {
    process(&[pid], pid, Some(pid))
}

/// A process the program `pid` of a pane started.
fn child_of(pid: u32) -> Lineage {
    process(&[5000, pid], pid, Some(pid))
}

/// A process whose parent has exited, still in the session of `pid`.
fn orphan_of(pid: u32) -> Lineage {
    process(&[5000], pid, None)
}

/// The bridge of [`HOST`].
fn job() -> Lineage {
    Lineage {
        root: Some(HOST),
        ..process(&[900, HOST, P0], P0, Some(P0))
    }
}

/// A process [`HOST`] started in a session of its own.
fn tool() -> Lineage {
    process(&[700, HOST, P0], 700, Some(P0))
}

/// A process the person started at the prompt of `%0`, beside [`HOST`].
fn persons() -> Lineage {
    process(&[701, P0], P0, Some(P0))
}

/// A person at `%0` of session `w`, who is client 1, and at most one agent.
struct Scene {
    wire: Wire,
    /// The number of the next client to connect.
    next: u64,
    /// The agent's client, once there is one.
    agent: u64,
}

impl Scene {
    /// The person alone, under the `[agents]` lines `agents`.
    fn of_person(agents: &str) -> Scene {
        let mut wire = Wire::with_agents(agents, INPUT_BACKLOG, PERSON);
        wire.request(PERSON, new_session(true));
        wire.state.start_queued_panes();
        wire.queued(PERSON);
        Scene {
            wire,
            next: PERSON + 1,
            agent: 0,
        }
    }

    /// The person, and agent 0 run as a job in `%0`, which made `%1`.
    fn new(agents: &str) -> Scene {
        let mut scene = Scene::of_person(agents);
        scene.agent(job());
        scene.split();
        scene
    }

    /// Connects the next client, from the process `peer`, and returns its
    /// number.
    fn join(&mut self, peer: Option<Lineage>) -> u64 {
        let n = self.next;
        self.next += 1;
        self.wire.join_from(n, peer);
        n
    }

    /// Has `bridge` say hello, which makes it agent 0.
    fn agent(&mut self, bridge: Lineage) {
        self.agent = self.join(Some(bridge));
        self.wire.hello(self.agent, Some(0));
        let welcome = ServerMessage::AgentWelcome { agent: 0 };
        assert_eq!(self.wire.queued(self.agent), [welcome]);
    }

    /// Has the agent ask to split `%0`, with the new pane's start queued.
    fn ask_split(&mut self) {
        self.wire.request(self.agent, split(1, Some(0), false));
    }

    /// Has the agent split `%0`, with the new pane started.
    fn split(&mut self) {
        self.ask_split();
        self.wire.state.start_queued_panes();
        self.wire.queued(self.agent);
    }

    /// Sends `msg` from a new client, whose process is `peer`, and returns
    /// the one reply.
    #[track_caller]
    fn ask(&mut self, peer: Option<Lineage>, msg: ClientMessage) -> ServerMessage {
        let n = self.join(peer);
        self.wire.request(n, msg);
        match <[ServerMessage; 1]>::try_from(self.wire.queued(n)) {
            Ok([reply]) => reply,
            Err(told) => panic!("expected one reply, got {told:?}"),
        }
    }

    /// Runs `line`, in no pane, from `peer`.
    #[track_caller]
    fn run(&mut self, peer: Option<Lineage>, line: &[&str]) -> ServerMessage {
        self.ask(peer, command(line, None))
    }

    /// Asserts that `peer` may run a command.
    #[track_caller]
    fn assert_allowed(&mut self, peer: Option<Lineage>) {
        let list = ["list-sessions", "-F", "#{session_name}"];
        assert_eq!(self.run(peer, &list), ran("w\n"));
    }

    /// Asserts that `peer` is refused a command, and told `error`.
    #[track_caller]
    fn assert_refused(&mut self, peer: Option<Lineage>, error: &str) {
        assert_eq!(self.run(peer, &["list-sessions"]), refused(error));
    }

    /// Asserts that `format` gives `lines` for the panes there are.
    #[track_caller]
    fn assert_panes(&mut self, format: &str, lines: &str) {
        let list = ["list-panes", "-a", "-F", format];
        assert_eq!(self.run(Some(outsider()), &list), ran(lines));
    }

    /// Asserts that `w` is the only session and the person its only client.
    #[track_caller]
    fn assert_person_attached(&mut self) {
        let list = ["list-sessions", "-F", "#{session_name} #{session_attached}"];
        assert_eq!(self.run(Some(outsider()), &list), ran("w 1\n"));
    }

    /// Replaces the configuration with one whose `[agents]` lines are
    /// `agents`.
    fn reload(&mut self, agents: &str) {
        let config = config_from(&format!("[agents]\n{agents}\n"));
        self.wire.state.handle(loaded(Ok(config)));
    }
}

/// Asserts that each of `lines` is refused to a process in the agent's pane,
/// with the same words.
#[track_caller]
fn assert_refused_in_an_agents_pane(lines: &[&[&str]]) {
    let mut scene = Scene::new("");
    for line in lines {
        let told = scene.run(Some(child_of(P1)), line);
        assert_eq!(told, refused(&in_pane(1)), "{line:?}");
    }
}

#[test]
fn a_command_from_an_agents_pane_is_refused() {
    let mut scene = Scene::new("");
    let grandchild = process(&[5002, 5001, P1], 5001, Some(P1));
    for peer in [child_of(P1), grandchild, orphan_of(P1)] {
        for pane in [Some(0), None] {
            let kill = command(&["kill-pane", "-t", "%0"], pane);
            let told = scene.ask(Some(peer.clone()), kill);
            assert_eq!(told, refused(&in_pane(1)), "{peer:?} {pane:?}");
        }
    }
    scene.assert_panes("#{pane_id}", "%0\n%1\n");
}

#[test]
fn reading_is_refused_too() {
    assert_refused_in_an_agents_pane(&[
        &["list-sessions"],
        &["capture-pane", "-p", "-t", "%0"],
        &["display-message", "-p", "x"],
    ]);
}

#[test]
fn an_agents_own_process_is_refused() {
    Scene::new("").assert_refused(Some(tool()), AGENTS);
}

#[test]
fn the_persons_shell_beside_an_agent_is_allowed() {
    Scene::new("").assert_allowed(Some(persons()));
}

#[test]
fn an_orphan_beside_an_agent_that_is_a_job_passes_for_the_persons() {
    Scene::new("").assert_allowed(Some(orphan_of(P0)));
}

#[test]
fn an_agent_that_is_its_panes_program_covers_the_pane() {
    let mut scene = Scene::of_person("");
    scene.agent(process(&[900, P0], P0, Some(P0)));
    for peer in [persons(), orphan_of(P0)] {
        scene.assert_refused(Some(peer), AGENTS);
    }
}

#[test]
fn a_persons_pane_is_allowed() {
    let mut scene = Scene::new("");
    scene.wire.request(PERSON, command(&["split-window"], None));
    scene.wire.state.start_queued_panes();
    let made = fixed_pid(PaneId(2));
    scene.assert_panes("#{pane_pid}", &format!("{P0}\n{made}\n{P1}\n"));
    scene.assert_allowed(Some(child_of(made)));
}

#[test]
fn new_and_attach_are_refused() {
    let mut scene = Scene::new("");
    let error = ServerMessage::Error {
        message: in_pane(1),
    };
    for msg in [new_detached("x"), attach_session("w", SIZE)] {
        assert_eq!(scene.ask(Some(child_of(P1)), msg), error);
    }
    scene.assert_person_attached();
}

#[test]
fn allow_lets_everything_through() {
    let mut scene = Scene::new("command-line = \"allow\"");
    let kill = scene.run(Some(child_of(P1)), &["kill-pane", "-t", "%0"]);
    assert_eq!(kill, ran(""));
    scene.assert_panes("#{pane_id}", "%1\n");
}

#[test]
fn a_refusal_comes_before_parsing() {
    assert_refused_in_an_agents_pane(&[
        &["no-such-command"],
        &["kill-pane", "--bad"],
        &["kill-pane", "-t", "%99"],
        &["if-pane-command", "-t", "%0", "vim", "", ""],
        &[],
    ]);
}

#[test]
fn a_program_that_outruns_its_panes_start_is_refused() {
    let mut scene = Scene::new("");
    scene.ask_split();
    let early = program(fixed_pid(PaneId(2)));
    scene.assert_refused(Some(early.clone()), UNKNOWN);
    scene.assert_allowed(Some(outsider()));
    scene.wire.state.start_queued_panes();
    scene.assert_refused(Some(early), &in_pane(2));
}

#[test]
fn an_unidentified_peer_is_refused_only_beside_an_agent() {
    let mut scene = Scene::of_person("");
    scene.assert_allowed(None);
    scene.agent(outsider());
    scene.assert_allowed(None);
    scene.split();
    scene.assert_refused(None, UNKNOWN);

    let mut scene = Scene::of_person("");
    scene.agent(job());
    scene.assert_refused(None, UNKNOWN);
}

#[test]
fn an_agents_pane_stays_refused_after_it_leaves() {
    let mut scene = Scene::new("");
    let client = ClientId(scene.agent);
    scene.wire.state.handle(StateMsg::ClientGone { client });
    scene.assert_refused(Some(child_of(P1)), &in_pane(1));
    scene.assert_allowed(Some(tool()));
}

#[test]
fn a_reload_changes_the_answer() {
    let mut scene = Scene::new("");
    scene.assert_refused(Some(child_of(P1)), &in_pane(1));
    scene.reload("command-line = \"allow\"");
    scene.assert_allowed(Some(child_of(P1)));
    scene.reload("");
    scene.assert_refused(Some(child_of(P1)), &in_pane(1));
    scene.assert_person_attached();
}

#[test]
fn a_nested_bridge_may_say_hello() {
    let mut scene = Scene::new("");
    let told = scene.ask(Some(child_of(P1)), hello(Some(1), Some("nested")));
    assert_eq!(told, ServerMessage::AgentWelcome { agent: 1 });
}

#[test]
fn a_refusal_is_logged_without_arguments() {
    let mut scene = Scene::new("");
    let words: [&[&str]; 2] = [
        &["send-keys", "-t", "%0", "secret"],
        &["send-keys -t %0 secret"],
    ];
    for line in words {
        let (_, logged) = capture_info(|| scene.run(Some(child_of(P1)), line));
        let expected = format!("{LOGGED} agent=agent 0 label=test agent pane=%1 request=send-keys");
        assert_eq!(logged, [expected], "{line:?}");
    }
    let (_, logged) = capture_info(|| scene.run(Some(tool()), &["kill-server"]));
    let expected = format!("{LOGGED} agent=agent 0 label=test agent request=kill-server");
    assert_eq!(logged, [expected]);
}

/// The command lines the history says were refused to `agent`, each with its
/// count.
fn refusals(scene: &Scene, agent: Option<AgentId>) -> Vec<(AgentEvent, u64)> {
    let mut events = scene.wire.state.agent_history.events_of(agent);
    events.retain(|(event, _)| matches!(event, AgentEvent::CommandLineRefused { .. }));
    events
}

/// A command line that named `command` and was refused for `reason`, `times`
/// times.
fn kept(
    command: Option<&'static str>,
    reason: CommandLineRefused,
    times: u64,
) -> (AgentEvent, u64) {
    (AgentEvent::CommandLineRefused { command, reason }, times)
}

#[test]
fn a_refused_command_line_is_kept_for_the_agent_it_belongs_to() {
    let agent = AgentId(0);
    let in_its_pane = CommandLineRefused::OwnedPane(PaneId(1));
    let mut scene = Scene::new("");
    scene.run(Some(child_of(P1)), &["kill-pane", "-t", "%0"]);
    for _ in 0..2 {
        scene.run(Some(tool()), &["lsp"]);
    }
    let mut expected = vec![
        kept(Some("kill-pane"), in_its_pane, 1),
        kept(Some("list-panes"), CommandLineRefused::Agent(agent), 2),
    ];
    assert_eq!(refusals(&scene, Some(agent)), expected);

    let client = ClientId(scene.agent);
    scene.wire.state.handle(StateMsg::ClientGone { client });
    scene.assert_refused(Some(child_of(P1)), &in_pane(1));
    expected.push(kept(Some("list-sessions"), in_its_pane, 1));
    assert_eq!(refusals(&scene, Some(agent)), expected);
    let newest = scene.wire.state.agent_history.entries().next_back();
    let by = &newest.expect("the refusal").by;
    assert_eq!(by.agent, Some(agent));
    assert_eq!(
        (by.label.as_str(), by.origin),
        ("test agent", Some(PaneId(0)))
    );
}

#[test]
fn a_refusal_that_names_no_agent_is_kept_under_none() {
    let mut scene = Scene::new("");
    scene.assert_refused(None, UNKNOWN);
    let unknown = kept(Some("list-sessions"), CommandLineRefused::Unknown, 1);
    assert_eq!(refusals(&scene, None), [unknown]);
}

#[test]
fn only_the_name_of_a_command_is_kept() {
    let mut scene = Scene::new("");
    for msg in [
        new_detached("hunter2"),
        attach_session("hunter2", SIZE),
        command(&["hunter2"], None),
        command(&[], None),
    ] {
        scene.ask(Some(child_of(P1)), msg);
    }
    let reason = CommandLineRefused::OwnedPane(PaneId(1));
    let expected = [
        kept(Some("new-session"), reason, 1),
        kept(Some("attach-session"), reason, 1),
        kept(None, reason, 2),
    ];
    assert_eq!(refusals(&scene, Some(AgentId(0))), expected);
    let history = format!("{:?}", scene.wire.state.agent_history);
    assert!(!history.contains("hunter2"), "{history}");
}
