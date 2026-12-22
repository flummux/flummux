//! `respawn-pane -k` into a named directory: the running program is stopped
//! only once a process can start there.

use std::path::Path;

use tempfile::TempDir;

use super::*;
use crate::start_dir::StartDir;

/// A server whose `%0` client 1 views, and command-line client 2.
struct Viewed {
    rig: Rig,
    /// Client 1's outbox, kept open so the client stays registered.
    _viewer: OutboxReceiver,
    /// `%0`'s writer end.
    first: FakePane,
    /// Client 2's outbox: where its results arrive.
    cli: OutboxReceiver,
    /// A directory a process can start in.
    dir: TempDir,
}

impl Viewed {
    async fn start() -> Viewed {
        let rig = Rig::start();
        let (viewer, first) = rig.create_with_pane().await;
        let cli = rig.connect(2, OUTBOX).await;
        Viewed {
            rig,
            _viewer: viewer,
            first,
            cli,
            dir: tempfile::tempdir().expect("tempdir"),
        }
    }

    /// Has client 2 run `respawn-pane -k -c DIR -t %0`.
    async fn kill_respawn(&self, dir: &Path) {
        let dir = dir.to_str().expect("utf-8 path");
        let line = ["respawn-pane", "-k", "-c", dir, "-t", "%0"];
        self.rig.request(2, command(&line, None)).await;
    }
}

#[tokio::test]
async fn a_kill_respawn_into_a_missing_directory_stops_nothing() {
    let mut v = Viewed::start().await;
    let missing = v.dir.path().join("missing");
    v.kill_respawn(&missing).await;
    let why = result(&mut v.cli).await.expect("the respawn is refused");
    let expected = format!("%0 was not respawned: cannot use the directory {missing:?}: ");
    assert!(why.starts_with(&expected), "{why}");
    v.rig.input(1, b"x").await;
    assert_eq!(next_write(&mut v.first).await, b"x");
    assert_eq!(v.rig.spawns(1).await.len(), 1);
}

#[tokio::test]
async fn a_kill_respawn_into_a_usable_directory_waits_for_the_old_program() {
    let mut v = Viewed::start().await;
    v.kill_respawn(v.dir.path()).await;
    let hung_up = timeout(GUARD, v.first.next_write()).await;
    assert_eq!(
        hung_up.expect("in time"),
        None,
        "the old program is hung up"
    );
    v.rig.send(process_exit(PANE)).await;
    assert_eq!(result(&mut v.cli).await, None);
    let (_, spec, _) = &v.rig.spawns(2).await[1];
    assert_eq!(spec.cwd, StartDir::Named(v.dir.path().to_owned()));
}
