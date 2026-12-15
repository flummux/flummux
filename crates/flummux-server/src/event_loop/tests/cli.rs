use tempfile::TempDir;

use super::keys::assert_no_write;
use super::reload::frames;
use super::*;
use crate::command::{Actor, Axis, Command, CommandError, CommandKind};
use crate::model::AgentId;
use crate::policy::Denied;
use crate::testing::config_from;

/// What the CLI refuses to run, and why.
const NOT_AVAILABLE: &str = "is not available from the command line";

/// Runs `line` as command-line client `n` and returns its result.
pub(super) async fn run(
    rig: &Rig,
    n: u64,
    rx: &mut OutboxReceiver,
    line: &[&str],
    pane: Option<u32>,
) -> Option<String> {
    rig.request(n, command(line, pane)).await;
    result(rx).await
}

/// Client 1 is attached to session `w` (pane 0). A command-line client 2
/// makes session `b`, splits its pane 1 left/right and so owns panes 1 (left)
/// and 2 (right, active).
pub(super) struct Fixture {
    pub(super) rig: Rig,
    /// Client 1's outbox, kept open so the client stays registered.
    pub(super) viewer: OutboxReceiver,
    /// Client 2's outbox: where its results arrive.
    pub(super) cli: OutboxReceiver,
    pub(super) first: FakePane,
    pub(super) second: FakePane,
    pub(super) third: FakePane,
}

impl Fixture {
    pub(super) async fn new() -> Fixture {
        let rig = Rig::start();
        let (viewer, first) = rig.create_with_pane().await;
        let mut cli = rig.connect(2, OUTBOX).await;
        let create = ClientMessage::NewSession {
            name: Some("b".into()),
            command: None,
            cwd: None,
            size: SIZE,
            attach: false,
        };
        rig.request(2, create).await;
        assert_eq!(
            recv(&mut cli).await,
            ServerMessage::SessionCreated { name: "b".into() }
        );
        let split = run(&rig, 2, &mut cli, &["split-window", "-h"], Some(1)).await;
        assert_eq!(split, None);
        let (second, third) = (rig.pane(PaneId(1)).await, rig.pane(PaneId(2)).await);
        Fixture {
            rig,
            viewer,
            cli,
            first,
            second,
            third,
        }
    }

    /// Runs `line` as client 2.
    pub(super) async fn run(&mut self, line: &[&str], pane: Option<u32>) -> Option<String> {
        run(&self.rig, 2, &mut self.cli, line, pane).await
    }
}

/// Client 1 is attached to a one-window session whose pane 0 is split into
/// `panes` panes in a row, with the last one active. Returns client 1's
/// outbox, command-line client 2's outbox and every pane's queue.
async fn row(rig: &Rig, panes: usize) -> (OutboxReceiver, OutboxReceiver, Vec<FakePane>) {
    let (viewer, first) = rig.create_with_pane().await;
    let mut queues = vec![first];
    for n in 1..panes {
        rig.input(1, b"\x02%").await;
        rig.settle().await;
        let n = u32::try_from(n).expect("a few panes");
        queues.push(rig.pane(PaneId(n)).await);
    }
    (viewer, rig.connect(2, OUTBOX).await, queues)
}

#[tokio::test]
async fn cli_select_pane_targets_flummux_pane() {
    let rig = Rig::start();
    let (_viewer, mut cli, mut panes) = row(&rig, 2).await;
    rig.input(1, b"\x02c").await;
    let _third = rig.pane(PaneId(2)).await;
    let select = run(&rig, 2, &mut cli, &["select-pane", "-L"], Some(1)).await;
    assert_eq!(select, None);
    rig.input(1, b"\x02px").await;
    assert_eq!(next_write(&mut panes[0]).await, b"x");
    rig.settle().await;
    assert_no_write(&mut panes[1]);
}

#[tokio::test]
async fn cli_select_pane_moves_from_the_flummux_pane_not_the_active_one() {
    let rig = Rig::start();
    let (_viewer, mut cli, mut panes) = row(&rig, 3).await;
    let select = run(&rig, 2, &mut cli, &["select-pane", "-L"], Some(1)).await;
    assert_eq!(select, None);
    rig.input(1, b"x").await;
    assert_eq!(next_write(&mut panes[0]).await, b"x");
    rig.settle().await;
    assert_no_write(&mut panes[1]);
    assert_no_write(&mut panes[2]);
}

#[tokio::test]
async fn cli_without_pane_uses_most_recent_session() {
    let mut f = Fixture::new().await;
    assert_eq!(f.run(&["send-keys", "x"], None).await, None);
    assert_eq!(next_write(&mut f.third).await, b"x");
    f.rig.settle().await;
    assert_no_write(&mut f.first);
}

#[tokio::test]
async fn highlight_pane_from_the_command_line_prints_nothing() {
    let mut f = Fixture::new().await;
    let run = &["highlight-pane", "-t", "%0", "-d", "500"];
    assert_eq!(f.run(run, None).await, None);
    let missing = f.run(&["highlight-pane", "-t", "%9"], None).await;
    assert_eq!(missing.as_deref(), Some("can't find pane: %9"));
    let short = f.run(&["highlight-pane", "-d", "50"], None).await;
    assert_eq!(
        short.as_deref(),
        Some("invalid argument \"50\" for highlight-pane")
    );
}

/// Asserts that command-line `word` is refused.
async fn assert_refused(word: &str) {
    let mut f = Fixture::new().await;
    let error = f.run(&[word], None).await.expect("refused");
    assert_eq!(error, format!("{word} {NOT_AVAILABLE}"));
}

#[tokio::test]
async fn cli_detach_is_refused() {
    assert_refused("detach-client").await;
}

#[tokio::test]
async fn cli_send_prefix_is_refused() {
    assert_refused("send-prefix").await;
}

#[tokio::test]
async fn switch_client_to_a_key_table_is_refused_from_the_command_line() {
    let mut f = Fixture::new().await;
    let error = f.run(&["switch-client", "-T", "t"], None).await;
    assert_eq!(
        error.as_deref(),
        Some("switch-client -T is not available from the command line")
    );
}

#[tokio::test]
async fn cli_unknown_command_errors() {
    let mut f = Fixture::new().await;
    let error = f.run(&["foo"], None).await;
    assert_eq!(error.as_deref(), Some("unknown command: foo"));
    assert_eq!(f.run(&[], None).await.as_deref(), Some("empty command"));
}

#[tokio::test]
async fn cli_for_a_missing_pane_or_session_errors() {
    let mut f = Fixture::new().await;
    let error = f.run(&["select-pane", "-L"], Some(9)).await;
    assert_eq!(error.as_deref(), Some("can't find pane: %9"));
    let rig = Rig::start();
    let mut cli = rig.connect(1, OUTBOX).await;
    let error = run(&rig, 1, &mut cli, &["select-pane", "-L"], None).await;
    assert_eq!(error.as_deref(), Some("no sessions"));
}

#[tokio::test]
async fn cli_if_pane_command_evaluates() {
    let mut f = Fixture::new().await;
    let line = ["if-pane-command", "^nvim$", "send-keys x", "send-keys y"];
    *f.rig.foreground.lock().unwrap() = Some("nvim".into());
    assert_eq!(f.run(&line, Some(1)).await, None);
    assert_eq!(next_write(&mut f.second).await, b"x");
    *f.rig.foreground.lock().unwrap() = Some("zsh".into());
    assert_eq!(f.run(&line, Some(2)).await, None);
    assert_eq!(next_write(&mut f.third).await, b"y");
}

/// Writes `text` as `name` in a new directory and runs `source-file` on it.
/// The directory is returned so that it outlives the reload.
async fn source(f: &mut Fixture, name: &str, text: Option<&str>) -> (Option<String>, TempDir) {
    let dir = tempfile::tempdir().expect("temporary directory");
    let file = dir.path().join(name);
    if let Some(text) = text {
        std::fs::write(&file, text).expect("write the config");
    }
    let path = file.to_str().expect("utf-8 path");
    (f.run(&["source-file", path], None).await, dir)
}

#[tokio::test]
async fn cli_source_file_replies_after_load() {
    let mut f = Fixture::new().await;
    let (result, _dir) = source(&mut f, "config.toml", Some("[options]\nprefix = \"C-a\"\n")).await;
    assert_eq!(result, None);
    f.rig.input(1, b"\x01c").await;
    let spawned = f.rig.spawns(4).await.len();
    assert_eq!(spawned, 4, "the new prefix opened a window");
}

#[tokio::test]
async fn cli_source_file_reports_a_bad_file() {
    let mut f = Fixture::new().await;
    let (result, _dir) = source(&mut f, "missing.toml", None).await;
    assert!(result.is_some_and(|text| text.contains("missing.toml")));
}

/// Client 1 attached to a one-pane session, and command-line client 2.
pub(super) async fn solo() -> (Rig, OutboxReceiver, FakePane, OutboxReceiver) {
    let rig = Rig::start();
    let (viewer, pane) = rig.create_with_pane().await;
    let cli = rig.connect(2, OUTBOX).await;
    (rig, viewer, pane, cli)
}

/// Whether a run of `updates` on `row` has text that `wanted` accepts.
fn drawn_on(updates: &[FrameUpdate], row: u16, wanted: impl Fn(&str) -> bool) -> bool {
    updates
        .iter()
        .flat_map(|update| &update.runs)
        .any(|run| run.row == row && wanted(&text(run)))
}

/// What client 1 of [`solo`] is sent once `line`, run from the command line,
/// has answered with nothing to print.
async fn drawn_by(line: &[&str]) -> Vec<FrameUpdate> {
    let (rig, mut viewer, _pane, mut cli) = solo().await;
    frames(&mut viewer);
    assert_eq!(run(&rig, 2, &mut cli, line, None).await, None, "{line:?}");
    frames(&mut viewer)
}

/// The error of `line` run from the command line of [`solo`] once client 1
/// has detached, leaving no client attached.
async fn run_with_no_client(line: &[&str]) -> Option<String> {
    let (rig, viewer, _pane, mut cli) = solo().await;
    rig.request(1, ClientMessage::Input(b"\x02d".to_vec()))
        .await;
    rig.settle().await;
    let error = run(&rig, 2, &mut cli, line, None).await;
    drop(viewer);
    error
}

#[tokio::test]
async fn cli_display_message_shows_on_a_client_of_the_session() {
    let updates = drawn_by(&["display-message", "hello"]).await;
    let drawn = drawn_on(&updates, SIZE.rows - 1, |t| t.starts_with("hello"));
    assert!(drawn, "the message is on the viewer's bottom row");
}

#[tokio::test]
async fn display_message_t_shows_on_the_targets_session() {
    let (rig, mut viewer, _pane, mut cli) = solo().await;
    rig.request(2, new_detached("b")).await;
    let created = ServerMessage::SessionCreated { name: "b".into() };
    assert_eq!(recv(&mut cli).await, created);
    let mut watcher = rig.connect_with(3, attach_session("b", SIZE)).await;
    rig.settle().await;
    frames(&mut viewer);
    frames(&mut watcher);
    let line = ["display-message", "-t", "%1", "#S:#D"];
    assert_eq!(run(&rig, 2, &mut cli, &line, Some(0)).await, None);
    let on_bottom = drawn_on(&frames(&mut watcher), SIZE.rows - 1, |t| {
        t.starts_with("b:%1")
    });
    assert!(on_bottom, "on b's client");
    assert!(frames(&mut viewer).is_empty(), "nothing on w's client");
}

#[tokio::test]
async fn cli_display_panes_takes_the_next_key_of_a_client_of_the_session() {
    let (rig, _viewer, mut pane, mut cli) = solo().await;
    let shown = run(&rig, 2, &mut cli, &["display-panes"], None).await;
    assert_eq!(shown, None);
    rig.input(1, b"x").await;
    rig.input(1, b"y").await;
    assert_eq!(next_write(&mut pane).await, b"y", "the numbers took the x");
}

#[tokio::test]
async fn cli_display_message_and_display_panes_without_an_attached_client_error() {
    for line in [&["display-message", "hello"][..], &["display-panes"]] {
        let error = run_with_no_client(line).await;
        assert_eq!(error.as_deref(), Some("no client attached"), "{line:?}");
    }
}

#[tokio::test]
async fn cli_source_file_does_not_need_its_pane() {
    let mut f = Fixture::new().await;
    let dir = tempfile::tempdir().expect("temporary directory");
    let file = dir.path().join("c.toml");
    std::fs::write(&file, "").expect("write the config");
    let path = file.to_str().expect("utf-8 path");
    let stale = f.run(&["source-file", path], Some(99)).await;
    assert_eq!(stale, None, "a pane that is gone does not block a reload");
}

/// Asserts that `line`, aimed at `pane`, fails with `expected`.
async fn assert_cli_error(line: &[&str], pane: Option<u32>, expected: &str) {
    let (rig, _viewer, _pane, mut cli) = solo().await;
    let error = run(&rig, 2, &mut cli, line, pane).await;
    assert_eq!(error.as_deref(), Some(expected));
}

#[tokio::test]
async fn cli_reports_a_synchronous_command_error() {
    assert_cli_error(&["select-pane", "-l"], None, "no last pane").await;
}

#[tokio::test]
async fn cli_disconnecting_during_a_reload_is_harmless() {
    let (rig, _viewer, _pane, _cli) = solo().await;
    let dir = tempfile::tempdir().expect("temporary directory");
    let file = dir.path().join("c.toml");
    std::fs::write(&file, "[options]\nprefix = \"C-a\"\n").expect("write the config");
    let path = file.to_str().expect("utf-8 path").to_owned();
    rig.request(2, command(&["source-file", &path], None)).await;
    rig.send(StateMsg::ClientGone {
        client: ClientId(2),
    })
    .await;
    // The new prefix only works once the load finished, after the requester
    // was gone, so the reload was applied and its report did not fail.
    timeout(GUARD, async {
        while rig.spawned.lock().unwrap().len() < 2 {
            rig.input(1, b"\x01c").await;
            rig.settle().await;
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the reload was applied");
}

/// The command line acts as the person who owns the socket: `[agents]` does
/// not apply, whichever pane a command names, an agent's own included.
#[test]
fn cli_runs_as_the_human_whatever_pane_it_names() {
    let (mut state, _spawned, _receivers, _clock) = fake_state(test_config(), INPUT_BACKLOG);
    let (tx, _viewer) = outbox::recording(OUTBOX);
    state.handle(StateMsg::ClientConnected {
        client: ClientId(1),
        tx,
    });
    state.handle(StateMsg::ClientRequest {
        client: ClientId(1),
        msg: new_session(true),
    });
    state.start_queued_panes();
    let agent = Actor::Agent {
        id: AgentId(7),
        origin_pane: Some(PaneId(0)),
    };
    let split = Command::SplitPane {
        pane: PaneId(0),
        axis: Axis::LeftRight,
        command: None,
        cwd: None,
        focus: false,
    };
    state.dispatch(&agent, split).expect("agents may split");
    state.start_queued_panes();
    let kill = state.dispatch(&agent, Command::KillPane { pane: PaneId(0) });
    assert!(matches!(
        kill,
        Err(CommandError::Denied(Denied {
            kind: CommandKind::KillPane,
            ..
        }))
    ));
    let typed = state.dispatch(
        &agent,
        Command::SendInput {
            pane: PaneId(0),
            bytes: b"x".to_vec(),
            typed: true,
        },
    );
    assert!(matches!(typed, Err(CommandError::Denied(_))));
    let ok = Some(ServerMessage::CommandResult {
        error: None,
        output: String::new(),
    });
    let mut cli =
        |line: &[&str], pane| state.command_line_request(ClientId(2), &args(line), Some(pane));
    assert_eq!(cli(&["select-pane", "-L"], 1), ok);
    assert_eq!(cli(&["send-keys", "x"], 0), ok);
    assert_eq!(cli(&["kill-pane"], 0), ok);
    let gone = Some(ServerMessage::CommandResult {
        error: Some("can't find pane: %0".into()),
        output: String::new(),
    });
    assert_eq!(cli(&["kill-pane"], 0), gone);
}

#[tokio::test]
async fn cli_kill_pane_takes_a_target() {
    let mut f = Fixture::new().await;
    let kill = command(&["kill-pane", "-t", "%1"], Some(2));
    f.rig.request(2, kill).await;
    let ok = ServerMessage::CommandResult {
        error: None,
        output: String::new(),
    };
    assert_eq!(recv(&mut f.cli).await, ok);
    let closed = timeout(GUARD, f.second.next_write()).await;
    assert_eq!(closed.expect("in time"), None, "%1 was closed");
    assert_eq!(f.run(&["send-keys", "x"], Some(2)).await, None);
    assert_eq!(next_write(&mut f.third).await, b"x");
    let missing = f.run(&["select-window", "-t", "9"], None).await;
    assert_eq!(missing.as_deref(), Some("can't find window: 9"));
}

/// Checks that nothing has reached `cli` once the state has handled
/// everything sent so far.
async fn unanswered(rig: &Rig, cli: &mut OutboxReceiver, why: &str) {
    rig.settle().await;
    let answer = cli.try_recv();
    assert!(answer.is_err(), "{why}: {answer:?}");
}

#[tokio::test]
async fn respawn_from_the_command_line_answers_after_the_new_start() {
    let rig = Rig::start_configured(config_from("[options]\nremain-on-exit = \"on\"\n"));
    let (_viewer, _first) = rig.create_with_pane().await;
    rig.send(process_exit(PANE)).await;
    let mut cli = rig.connect(2, OUTBOX).await;
    let release = rig.hold_next_spawn();
    let respawn = |kill: &[&'static str]| {
        let line = [&["respawn-pane"], kill, &["-t", "%0"]].concat();
        command(&line, None)
    };
    rig.request(2, respawn(&[])).await;
    unanswered(&rig, &mut cli, "answered before the new start").await;
    release.send(()).expect("the start is waiting");
    assert_eq!(result(&mut cli).await, None);

    rig.request(2, respawn(&["-k"])).await;
    unanswered(&rig, &mut cli, "answered while the old process runs").await;
    let release = rig.hold_next_spawn();
    rig.send(process_exit(PANE)).await;
    unanswered(&rig, &mut cli, "answered at the old process's exit").await;
    release.send(()).expect("the start is waiting");
    assert_eq!(result(&mut cli).await, None);
    assert_eq!(rig.spawns(3).await.len(), 3);
}

#[tokio::test]
async fn command_line_choose_tree_shows_on_the_latest_client() {
    let updates = drawn_by(&["choose-tree", "-F", "x"]).await;
    let drawn = drawn_on(&updates, 0, |t| t.contains("choose-tree"));
    assert!(drawn, "the tree is on the viewer's screen");
}

#[tokio::test]
async fn command_line_choose_tree_without_a_client_fails() {
    let error = run_with_no_client(&["choose-tree"]).await;
    assert_eq!(error.as_deref(), Some("no client attached"));
}

#[tokio::test]
async fn a_search_without_a_pattern_cannot_ask_from_the_command_line() {
    let mut f = Fixture::new().await;
    assert_eq!(f.run(&["copy-mode"], Some(2)).await, None);
    let error = f.run(&["send-keys", "-X", "search-forward"], Some(2)).await;
    assert_eq!(error.as_deref(), Some("send-keys needs PATTERN"));
    let error = f
        .run(&["send-keys", "-X", "search-backward", "zzz"], Some(2))
        .await;
    assert_eq!(error.as_deref(), Some("no match for \"zzz\""));
}
