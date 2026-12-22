//! `respawn-pane -k` into a named directory: the running program is stopped
//! only once a process can start there.

use super::cli::run;
use super::*;
use crate::start_dir::StartDir;

/// Client 1 viewing `%0`, `%0`'s writer end and command-line client 2.
async fn viewed(rig: &Rig) -> (OutboxReceiver, FakePane, OutboxReceiver) {
    let (viewer, first) = rig.create_with_pane().await;
    let cli = rig.connect(2, OUTBOX).await;
    (viewer, first, cli)
}

/// `respawn-pane -k -c DIR -t %0`.
fn kill_respawn(dir: &str) -> [&str; 6] {
    ["respawn-pane", "-k", "-c", dir, "-t", "%0"]
}

#[tokio::test]
async fn a_kill_respawn_into_a_missing_directory_stops_nothing() {
    let rig = Rig::start();
    let (_viewer, mut first, mut cli) = viewed(&rig).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let missing = dir.path().join("missing");
    let line = kill_respawn(missing.to_str().expect("utf-8 path"));
    let error = run(&rig, 2, &mut cli, &line, None).await;
    let why = error.expect("the respawn is refused");
    let expected = format!("%0 was not respawned: cannot use the directory {missing:?}: ");
    assert!(why.starts_with(&expected), "{why}");
    rig.input(1, b"x").await;
    assert_eq!(next_write(&mut first).await, b"x");
    assert_eq!(rig.spawns(1).await.len(), 1);
}

#[tokio::test]
async fn a_kill_respawn_into_a_usable_directory_waits_for_the_old_program() {
    let rig = Rig::start();
    let (_viewer, mut first, mut cli) = viewed(&rig).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let line = kill_respawn(dir.path().to_str().expect("utf-8 path"));
    rig.request(2, command(&line, None)).await;
    let hung_up = timeout(GUARD, first.next_write()).await;
    assert_eq!(
        hung_up.expect("in time"),
        None,
        "the old program is hung up"
    );
    rig.send(process_exit(PANE)).await;
    assert_eq!(result(&mut cli).await, None);
    let (_, spec, _) = &rig.spawns(2).await[1];
    assert_eq!(spec.cwd, StartDir::Named(dir.path().to_owned()));
}
