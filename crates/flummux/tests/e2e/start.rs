//! Starting a server that cannot start yet, or at all.

use std::fs::File;
use std::process::Output;

use rustix::fs::{FlockOperation, flock};

use crate::harness::{Harness, NEW_DETACHED};

/// Runs [`NEW_DETACHED`] while the test holds the server's lock, as a server
/// that is shutting down does, and frees the lock once a server that was
/// started has found it held.
async fn new_while_the_name_is_held(h: &Harness) -> Output {
    let held = File::create(h.lock_path()).expect("create the lock file");
    flock(&held, FlockOperation::NonBlockingLockExclusive).expect("take the lock");
    let release = async {
        h.server_logs("a server is already running").await;
        drop(held);
    };
    let (out, ()) = tokio::join!(h.script(NEW_DETACHED), release);
    out
}

#[tokio::test]
async fn a_start_during_a_shutdown_waits_for_the_name() {
    let h = Harness::new("st1");
    let out = new_while_the_name_is_held(&h).await;
    assert!(out.status.success(), "{out:?}");
    assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{out:?}");
    h.end_with_only_session("0").await;
}

#[tokio::test]
async fn the_config_warning_is_printed_once_however_many_starts_it_takes() {
    let h = Harness::new("st2");
    h.write_default_config("[agents]\nallow = [\"pane.focus\"]\n");
    let out = new_while_the_name_is_held(&h).await;
    assert!(out.status.success(), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(stderr.matches("flummux: warning: ").count(), 1, "{stderr}");
    h.end_with_only_session("0").await;
}
