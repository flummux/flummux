//! Closing and renaming sessions and windows from a command line or a key.

use super::agent::{agent, split};
use super::cli::{Fixture, run, solo};
use super::*;

/// Reads from `rx` until the client is detached, and returns why.
async fn detached(rx: &mut OutboxReceiver) -> DetachReason {
    loop {
        if let ServerMessage::Detached { reason } = recv(rx).await {
            return reason;
        }
    }
}

/// The output of `line`, run as client 2 in `pane`, which must succeed.
async fn printed(f: &mut Fixture, line: &[&str], pane: Option<u32>) -> String {
    f.rig.request(2, command(line, pane)).await;
    match recv(&mut f.cli).await {
        ServerMessage::CommandResult {
            error: None,
            output,
        } => output,
        other => panic!("{line:?} did not succeed: {other:?}"),
    }
}

/// Asserts that `pane`'s process was hung up.
async fn assert_hung_up(pane: &mut FakePane) {
    let closed = timeout(GUARD, pane.next_write()).await;
    assert_eq!(closed.expect("in time"), None, "the pane was closed");
}

#[tokio::test]
async fn cli_kill_session_detaches_only_that_sessions_clients() {
    let mut f = Fixture::new().await;
    assert_eq!(f.run(&["kill-session", "-t", "w"], None).await, None);
    assert_eq!(detached(&mut f.viewer).await, DetachReason::SessionExited);
    assert_hung_up(&mut f.first).await;
    assert_eq!(f.run(&["send-keys", "x"], Some(2)).await, None);
    assert_eq!(next_write(&mut f.third).await, b"x");
}

#[tokio::test]
async fn cli_kill_window_closes_a_window_another_client_is_looking_at() {
    let mut f = Fixture::new().await;
    f.rig.input(1, b"\x02c").await;
    let mut opened = f.rig.pane(PaneId(3)).await;
    assert_eq!(f.run(&["kill-window", "-t", "w:1"], None).await, None);
    assert_hung_up(&mut opened).await;
    f.rig.settle().await;
    let told = queued(&mut f.viewer);
    assert!(
        !told
            .iter()
            .any(|msg| matches!(msg, ServerMessage::Detached { .. })),
        "{told:?}"
    );
    assert_eq!(f.run(&["kill-window", "-t", "w:0"], None).await, None);
    assert_eq!(detached(&mut f.viewer).await, DetachReason::SessionExited);
}

#[tokio::test]
async fn missing_targets_read_like_tmux() {
    let mut f = Fixture::new().await;
    let cases: [(&[&str], &str); 4] = [
        (&["kill-session", "-t", "nope"], "can't find session: nope"),
        (&["kill-window", "-t", "@9"], "can't find window: @9"),
        (
            &["rename-session", "-t", "$9", "x"],
            "can't find session: $9",
        ),
        (&["rename-window", "-t", ":7", "x"], "can't find window: 7"),
    ];
    for (line, error) in cases {
        assert_eq!(f.run(line, None).await.as_deref(), Some(error), "{line:?}");
    }
}

#[tokio::test]
async fn renames_take_targets_and_default_to_the_current_session() {
    let mut f = Fixture::new().await;
    assert_eq!(
        f.run(&["rename-session", "-t", "w", "work"], None).await,
        None
    );
    assert_eq!(f.run(&["kill-session", "-t", "work"], None).await, None);
    assert_eq!(detached(&mut f.viewer).await, DetachReason::SessionExited);
    assert_eq!(f.run(&["rename-window", "x"], Some(2)).await, None);
    let names = ["list-windows", "-F", "#{window_name}"];
    assert_eq!(printed(&mut f, &names, Some(2)).await, "x\n");
    let empty = f.run(&["rename-window", ""], Some(2)).await;
    assert_eq!(empty.as_deref(), Some("invalid window name: \"\""));
}

#[tokio::test]
async fn a_rename_without_a_name_cannot_ask_from_the_command_line() {
    let mut f = Fixture::new().await;
    for command in ["rename-window", "rename-session"] {
        let error = f.run(&[command], Some(2)).await;
        assert_eq!(error, Some(format!("{command} needs NAME")), "{command}");
    }
}

#[tokio::test]
async fn a_bound_kill_session_ends_the_session_of_the_client_that_pressed_it() {
    let keys = key_table(
        "C-b",
        "none",
        10,
        &[(Table::Prefix, "X", "kill-session", false)],
    );
    let rig = Rig::start_keyed(keys);
    let (mut rx, _pane) = rig.create_with_pane().await;
    rig.input(1, b"\x02X").await;
    assert_eq!(detached(&mut rx).await, DetachReason::SessionExited);
    rig.ends_once_gone(1).await;
}

/// The clients of a rig whose session `w` has a person (client 1), an agent
/// started in `%0` (client 2) and a command-line client 3.
struct Crowd {
    rig: Rig,
    agent: OutboxReceiver,
    cli: OutboxReceiver,
    _person: OutboxReceiver,
    _first: FakePane,
}

impl Crowd {
    async fn new() -> Crowd {
        let rig = Rig::start();
        let (person, first) = rig.create_with_pane().await;
        let agent = agent(&rig, 2, Some(0), 0).await;
        let cli = rig.connect(3, OUTBOX).await;
        Crowd {
            rig,
            agent,
            cli,
            _person: person,
            _first: first,
        }
    }

    /// Has the command-line client kill session `w`.
    async fn kill_w(&mut self) {
        let line = ["kill-session", "-t", "w"];
        assert_eq!(run(&self.rig, 3, &mut self.cli, &line, None).await, None);
    }

    /// Asserts that the agent is next sent the error `why` in reply to
    /// request 1.
    async fn agent_refused(&mut self, why: &str) {
        let result = Err(why.to_owned());
        let refused = ServerMessage::AgentReply { id: 1, result };
        assert_eq!(recv(&mut self.agent).await, refused);
    }
}

#[tokio::test]
async fn killing_the_session_an_agent_runs_in_leaves_it_working() {
    let mut c = Crowd::new().await;
    c.kill_w().await;
    c.rig.request(2, split(1, None, false)).await;
    c.agent_refused("can't find pane: %0").await;
}

#[tokio::test]
async fn killing_a_session_answers_the_agents_owed_start() {
    let mut c = Crowd::new().await;
    let release = c.rig.hold_next_spawn();
    c.rig.request(2, split(1, None, false)).await;
    c.kill_w().await;
    c.agent_refused("%1 was closed before its process started")
        .await;
    release.send(()).expect("the start is waiting");
    c.rig.settle().await;
    assert_eq!(queued(&mut c.agent), []);
}

#[tokio::test]
async fn killing_the_last_session_ends_the_server_once_its_clients_go() {
    let (rig, mut viewer, _pane, mut cli) = solo().await;
    assert_eq!(run(&rig, 2, &mut cli, &["kill-session"], None).await, None);
    assert_eq!(detached(&mut viewer).await, DetachReason::SessionExited);
    rig.send(StateMsg::ClientGone {
        client: ClientId(2),
    })
    .await;
    rig.ends_once_gone(1).await;
}

#[tokio::test]
async fn cli_kill_server_replies_then_the_server_ends() {
    let mut f = Fixture::new().await;
    assert_eq!(f.run(&["kill-server"], Some(2)).await, None);
    assert_eq!(detached(&mut f.viewer).await, DetachReason::ServerExiting);
    for pane in [&mut f.first, &mut f.second, &mut f.third] {
        assert_hung_up(pane).await;
    }
    f.rig.ends().await;
}

#[tokio::test]
async fn kill_server_needs_no_session_and_no_live_pane() {
    let rig = Rig::start();
    let _agent = agent(&rig, 1, None, 0).await;
    let mut cli = rig.connect(2, OUTBOX).await;
    assert_eq!(
        run(&rig, 2, &mut cli, &["kill-server"], Some(9)).await,
        None
    );
    rig.ends().await;
}

#[tokio::test]
async fn a_bound_kill_server_ends_the_server() {
    let keys = key_table(
        "C-b",
        "none",
        10,
        &[(Table::Prefix, "K", "kill-server", false)],
    );
    let rig = Rig::start_keyed(keys);
    let (mut rx, _pane) = rig.create_with_pane().await;
    rig.input(1, b"\x02K").await;
    assert_eq!(detached(&mut rx).await, DetachReason::ServerExiting);
    rig.ends().await;
}

#[tokio::test]
async fn a_signal_answers_what_is_owed_too() {
    let (rig, mut viewer, _pane, mut cli) = solo().await;
    let _held = rig.hold_next_spawn();
    rig.request(2, command(&["split-window"], Some(0))).await;
    rig.send(StateMsg::Shutdown).await;
    let owed = result(&mut cli).await;
    assert_eq!(
        owed.as_deref(),
        Some("%1 was closed before its process started")
    );
    assert_eq!(detached(&mut viewer).await, DetachReason::ServerExiting);
    rig.ends().await;
}
