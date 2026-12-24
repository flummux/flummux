//! Starting a pane's process off the state task: what everyone else sees
//! while a start is under way, and how its requester is answered.

use super::cli::{run, solo};
use super::*;
use crate::start_dir::StartDir;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_slow_pane_start_holds_up_nothing_else() {
    let rig = Rig::start();
    let (mut viewer, mut first) = rig.create_with_pane().await;
    let mut creator = rig.connect(2, OUTBOX).await;
    let release = rig.hold_next_spawn();
    rig.request(2, new_detached("bg")).await;
    rig.input(1, b"x").await;
    let typed = timeout(GUARD, first.next_write()).await;
    assert_eq!(typed.expect("typed while held"), Some(b"x".to_vec()));
    rig.output(b"hi").await;
    let drawn = timeout(GUARD, async {
        while !draws(&frame(&mut viewer).await, 0, 0, 'h') {}
    })
    .await;
    drawn.expect("a frame while the start is held");
    let mut cli = rig.connect(3, OUTBOX).await;
    rig.request(3, command(&["display-message", "m"], Some(0)))
        .await;
    let answered = timeout(GUARD, result(&mut cli)).await;
    assert_eq!(answered.expect("another command answered while held"), None);
    assert!(creator.try_recv().is_err(), "new -d waits for its pane");
    release.send(()).expect("the start is waiting");
    let answer = timeout(GUARD, creator.recv())
        .await
        .expect("answered once started");
    assert_eq!(answer, Some(created("bg")));
}

/// Client 1 viewing pane 0, and a command-line client 2 whose
/// `split-window -h` has made pane 1, whose start is held.
struct HeldSplit {
    rig: Rig,
    viewer: OutboxReceiver,
    /// Client 2's outbox.
    cli: OutboxReceiver,
    /// Lets pane 1's start go ahead.
    release: std::sync::mpsc::Sender<()>,
}

impl HeldSplit {
    /// Sets the scene, once client 1 has been drawn the new border.
    async fn new() -> HeldSplit {
        let (rig, mut viewer, _first, cli) = solo().await;
        let release = rig.hold_next_spawn();
        rig.request(2, command(&["split-window", "-h"], None)).await;
        border_drawn(&mut viewer).await;
        HeldSplit {
            rig,
            viewer,
            cli,
            release,
        }
    }

    /// Lets pane 1's start go ahead.
    fn release(&self) {
        self.release.send(()).expect("the start is waiting");
    }
}

#[tokio::test]
async fn a_command_line_split_is_answered_once_its_pane_starts() {
    let mut s = HeldSplit::new().await;
    let answer = s.cli.try_recv();
    assert!(answer.is_err(), "answered while held: {answer:?}");
    s.release();
    assert_eq!(result(&mut s.cli).await, None);
}

#[tokio::test]
async fn a_command_line_start_that_fails_reports_why() {
    const WHY: &str = "%1 did not start: cannot start the pane's process: cannot start the command";
    for line in [&["split-window", "-h"][..], &["new-window"]] {
        let rig = Rig::start();
        let (_viewer, _first) = rig.create_with_pane().await;
        let mut cli = rig.connect(2, OUTBOX).await;
        rig.fail_next_spawn();
        rig.request(2, command(line, None)).await;
        let why = result(&mut cli).await.unwrap_or_default();
        assert!(why.starts_with(WHY), "{line:?}: {why}");
    }
}

/// A fresh server whose first pane will not start, and client 1, which has
/// sent `request`.
async fn first_pane_fails(request: ClientMessage) -> (Rig, OutboxReceiver) {
    let rig = Rig::start();
    rig.fail_next_spawn();
    let rx = rig.connect(1, OUTBOX).await;
    rig.request(1, request).await;
    (rig, rx)
}

/// Asserts `msg` is an `Error` saying the first pane did not start.
fn assert_first_pane_failed(msg: &ServerMessage) {
    let ServerMessage::Error { message } = msg else {
        panic!("expected an error, got {msg:?}");
    };
    assert!(message.starts_with("%0 did not start: "), "{message}");
}

#[tokio::test]
async fn new_detached_whose_pane_cannot_start_gets_the_error_and_the_server_ends() {
    let (rig, mut rx) = first_pane_fails(new_detached("bg")).await;
    assert_first_pane_failed(&recv(&mut rx).await);
    rig.ends_once_gone(1).await;
}

#[tokio::test]
async fn a_server_whose_first_pane_cannot_start_exits_when_its_client_leaves() {
    let (rig, mut rx) = first_pane_fails(new_session(true)).await;
    let mut told = vec![recv(&mut rx).await];
    while !matches!(told.last(), Some(ServerMessage::Detached { .. })) {
        told.push(recv(&mut rx).await);
    }
    let name = "w".to_owned();
    assert_eq!(told[0], ServerMessage::Attached { name });
    let [.., why, ServerMessage::Detached { reason }] = &told[..] else {
        panic!("an error, then the detach: {told:?}");
    };
    assert_eq!(*reason, DetachReason::SessionExited);
    assert_first_pane_failed(why);
    rig.ends_once_gone(1).await;
}

#[tokio::test]
async fn a_command_line_client_that_leaves_before_its_pane_starts_leaves_the_pane() {
    let s = HeldSplit::new().await;
    s.rig
        .send(StateMsg::ClientGone {
            client: ClientId(2),
        })
        .await;
    s.release();
    let mut second = s.rig.pane(PaneId(1)).await;
    s.rig.input(1, b"y").await;
    assert_eq!(next_write(&mut second).await, b"y");
    assert!(!s.rig.task.is_finished(), "the server carries on");
}

#[tokio::test]
async fn a_pane_killed_before_it_starts_answers_its_command_line_with_why() {
    let mut s = HeldSplit::new().await;
    let mut killer = s.rig.connect(3, OUTBOX).await;
    s.rig.request(3, command(&["kill-pane"], Some(1))).await;
    assert_eq!(result(&mut killer).await, None);
    let why = result(&mut s.cli).await;
    let closed = "%1 was closed before its process started";
    assert_eq!(why.as_deref(), Some(closed));
    let gone = |update: &FrameUpdate| keys::cell_at(update, 0, 10).is_some_and(|c| c.ch != '│');
    while !gone(&frame(&mut s.viewer).await) {}
    s.release();
    s.rig.pane(PaneId(1)).await;
}

#[tokio::test]
async fn a_process_that_exits_before_its_start_is_reported_still_answers_success() {
    let mut s = HeldSplit::new().await;
    let pane = PaneId(1);
    s.rig.send(process_exit(pane)).await;
    s.release();
    assert_eq!(result(&mut s.cli).await, None);
}

#[tokio::test]
async fn a_split_from_the_command_line_takes_its_arguments() {
    let (rig, _viewer, _first, mut cli) = solo().await;
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().to_str().expect("utf-8 path");
    let line = ["split-window", "-d", "-c", path, "-t", "%0", "cat", "-u"];
    assert_eq!(run(&rig, 2, &mut cli, &line, None).await, None);
    let (_, spec, _) = &rig.spawns(2).await[1];
    assert_eq!(spec.cwd, StartDir::Named(dir.path().to_owned()));
    assert_eq!(spec.argv, ["cat", "-u"]);
}

#[tokio::test]
async fn a_key_binding_split_that_cannot_start_shows_why() {
    let rig = Rig::start();
    let (mut viewer, _first) = rig.create_with_pane().await;
    rig.fail_next_spawn();
    rig.input(1, b"\x02%").await;
    let shows_why = |update: &FrameUpdate| {
        message::bottom(update).is_some_and(|(row, _)| row.starts_with("%1 did not start"))
    };
    while !shows_why(&frame(&mut viewer).await) {}
}

#[tokio::test]
async fn input_typed_while_a_start_is_held_arrives_once_it_starts() {
    let rig = Rig::start();
    let (_viewer, _first) = rig.create_with_pane().await;
    let release = rig.hold_next_spawn();
    rig.input(1, b"\x02%").await;
    rig.input(1, b"ab").await;
    rig.settle().await;
    release.send(()).expect("the start is waiting");
    let mut second = rig.pane(PaneId(1)).await;
    let mut typed = Vec::new();
    while typed.len() < 2 {
        typed.extend(next_write(&mut second).await);
    }
    assert_eq!(typed, b"ab");
}
