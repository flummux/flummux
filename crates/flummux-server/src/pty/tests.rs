use std::time::Duration;

use super::*;
use crate::testing::FixedProbe;

/// Only a guard against hangs: every wait below ends on a condition.
const GUARD: Duration = Duration::from_secs(10);
const PANE: PaneId = PaneId(3);
const SIZE: Size = Size { cols: 80, rows: 24 };

fn spec(argv: &[&str]) -> SpawnSpec {
    SpawnSpec {
        argv: argv.iter().map(|a| (*a).to_owned()).collect(),
        cwd: None,
        env: Vec::new(),
    }
}

fn sh(script: &str) -> SpawnSpec {
    spec(&["/bin/sh", "-c", script])
}

fn start(spec: SpawnSpec) -> (PaneHandle, mpsc::Receiver<PaneEvent>) {
    let (events, rx) = mpsc::channel(64);
    let handle = PtySpawner::new(events)
        .spawn(PANE, spec, SIZE)
        .expect("spawn succeeds");
    (handle, rx)
}

async fn next(rx: &mut mpsc::Receiver<PaneEvent>) -> Option<PaneEvent> {
    timeout(GUARD, rx.recv()).await.expect("event arrives")
}

/// Collects output until `Exited` (which must be the last event) or, if
/// given, until the output contains `needle`.
async fn collect(rx: &mut mpsc::Receiver<PaneEvent>, needle: Option<&str>) -> String {
    let mut out = String::new();
    while needle.is_none_or(|n| !out.contains(n)) {
        match next(rx).await.expect("channel open until Exited") {
            PaneEvent::Output { pane, bytes } => {
                assert_eq!(pane, PANE);
                assert!(bytes.len() <= MAX_CHUNK);
                out.push_str(&String::from_utf8_lossy(&bytes));
            }
            PaneEvent::Exited { pane } => {
                assert_eq!(pane, PANE);
                return out;
            }
        }
    }
    out
}

async fn collect_until_exit(rx: &mut mpsc::Receiver<PaneEvent>) -> String {
    collect(rx, None).await
}

#[tokio::test]
async fn output_then_exactly_one_exit() {
    let (handle, mut rx) = start(sh("printf hi"));
    assert!(collect_until_exit(&mut rx).await.contains("hi"));
    // The tasks end after `Exited`, so the channel closes with nothing
    // further, unless the handle's sender is what keeps it open.
    drop(handle);
    assert_eq!(next(&mut rx).await, None);
}

#[tokio::test]
async fn requests_reach_the_pty() {
    let (handle, mut rx) = start(sh("stty size; read _; stty size"));
    // Resizing before the first `stty` has run would race it.
    collect(&mut rx, Some("24 80")).await;
    let resize = PaneRequest::Resize(Size::new(100, 30));
    handle.tx.send(resize).await.expect("pane is listening");
    let newline = PaneRequest::Write(b"\n".to_vec());
    handle.tx.send(newline).await.expect("pane is listening");
    assert!(collect_until_exit(&mut rx).await.contains("30 100"));
}

#[tokio::test]
async fn dropping_handle_ends_the_pane() {
    let (handle, mut rx) = start(spec(&["/bin/cat"]));
    drop(handle);
    collect_until_exit(&mut rx).await;
}

/// A writer whose first write signals that it started and then never
/// completes, like a write to a child that is not reading.
struct Stalled(Option<oneshot::Sender<()>>);

impl PaneWriter for Stalled {
    async fn write_all(&mut self, _: &[u8]) -> Result<(), String> {
        if let Some(started) = self.0.take() {
            let _ = started.send(());
        }
        std::future::pending().await
    }

    fn resize(&self, _: PtySize) -> Result<(), String> {
        Ok(())
    }
}

#[tokio::test]
async fn dropping_handle_ends_a_pane_blocked_in_a_write() {
    let (tx, rx) = mpsc::channel(REQUEST_QUEUE);
    let (handle, alive_rx) = PaneHandle::new(tx, Box::new(FixedProbe::default()));
    let (hangup_tx, hangup_rx) = oneshot::channel();
    let (started_tx, started_rx) = oneshot::channel();
    let task = tokio::spawn(write_task(
        Stalled(Some(started_tx)),
        rx,
        alive_rx,
        hangup_tx,
    ));
    let write = PaneRequest::Write(vec![0]);
    handle.tx.send(write).await.expect("task is listening");
    // Dropping any earlier could let the task skip the write altogether.
    started_rx.await.expect("the write started");
    drop(handle);
    timeout(GUARD, task)
        .await
        .expect("the task ends")
        .expect("the task does not panic");
    assert!(hangup_rx.await.is_err(), "the reader is told to let go");
}

#[tokio::test]
async fn exits_when_a_background_job_keeps_the_pty_open() {
    let (_handle, mut rx) = start(sh("sleep 5 & printf done"));
    assert!(collect_until_exit(&mut rx).await.contains("done"));
}

/// A reader that always has output ready, like a PTY whose descendant
/// writes faster than the server drains it.
struct Flooding;

impl PaneReader for Flooding {
    fn read(&mut self, buf: &mut [u8]) -> impl Future<Output = std::io::Result<usize>> + Send {
        buf.fill(b'y');
        std::future::ready(Ok(buf.len()))
    }
}

#[tokio::test]
async fn exits_when_a_descendant_never_stops_writing() {
    let child = tokio::process::Command::new("/usr/bin/true")
        .spawn()
        .expect("spawn succeeds");
    let (events, mut rx) = mpsc::channel(64);
    let (_hangup_tx, hangup_rx) = oneshot::channel();
    tokio::spawn(read_task(PANE, Flooding, child, events, hangup_rx));
    // Output is discarded: the flood never ends, so keeping it would
    // exhaust memory before the guard could report the hang.
    let after_output = async {
        loop {
            match rx.recv().await {
                Some(PaneEvent::Output { .. }) => {}
                other => return other,
            }
        }
    };
    let last = timeout(GUARD, after_output).await.expect("the pane exits");
    assert_eq!(last, Some(PaneEvent::Exited { pane: PANE }));
}

#[tokio::test]
async fn dropping_handle_ends_a_pane_that_ignores_hangup() {
    let (handle, mut rx) = start(sh("trap '' HUP; printf R; while :; do sleep 1; done"));
    collect(&mut rx, Some("R")).await;
    drop(handle);
    collect_until_exit(&mut rx).await;
}

#[tokio::test]
async fn env_and_cwd_are_applied() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut pane = sh(r#"printf "%s %s" "$FLUMMUX_PANE" "$PWD""#);
    pane.cwd = Some(dir.path().to_owned());
    pane.env = vec![("FLUMMUX_PANE".to_owned(), "%3".to_owned())];
    let (_handle, mut rx) = start(pane);
    let out = collect_until_exit(&mut rx).await;
    let dir = dir.path().canonicalize().expect("canonical path");
    assert!(out.contains("%3 "), "{out}");
    assert!(out.contains(dir.to_str().expect("utf-8 path")), "{out}");
}

#[test]
fn empty_argv_is_rejected() {
    let (events, _rx) = mpsc::channel(1);
    let result = PtySpawner::new(events).spawn(PANE, spec(&[]), SIZE);
    assert!(matches!(result, Err(SpawnError::EmptyCommand)));
}

#[tokio::test]
async fn missing_binary_is_an_error_not_a_panic() {
    let (events, _rx) = mpsc::channel(8);
    let result = PtySpawner::new(events).spawn(PANE, spec(&["/nonexistent"]), SIZE);
    assert!(matches!(result, Err(SpawnError::Pty(_))), "{result:?}");
}
