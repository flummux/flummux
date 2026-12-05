//! A server told to stop must let its connections say goodbye and its panes'
//! processes end first.
//!
//! Alone in its own test binary because it sends SIGTERM to the whole
//! process, which every server in that process would obey.
#![cfg(test)]
#![expect(
    dead_code,
    reason = "shares the support module with other test binaries"
)]

mod fifo;
mod support;

use std::thread;

use fifo::{closed, fifo};
use flummux_protocol::{DetachReason, ServerMessage};
use flummux_server::{ServeOutcome, serve};
use rustix::process::{Signal, getpid, kill_process};
use support::{TestClient, options, sh, temp_paths};
use tokio::net::unix::pipe;
use tokio::sync::oneshot;
use tokio::time::timeout;

#[tokio::test]
async fn stopping_the_server_says_goodbye_and_kills_every_pane() {
    let (dir, paths) = temp_paths();
    let path = fifo(dir.path());
    let held = pipe::OpenOptions::new()
        .open_receiver(&path)
        .expect("open the FIFO")
        .into_blocking_fd()
        .expect("make the FIFO blocking");
    let opts = options(&paths);
    // The server gets a runtime of its own that ends when `serve` returns, as
    // in the real binary: the goodbye must be written, and the panes' processes
    // killed, before `serve` does.
    let (done, finished) = oneshot::channel();
    let server = thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("build the server runtime");
        let outcome = rt.block_on(serve(opts)).expect("serve succeeds");
        drop(rt);
        // The receiver may be gone if the test already failed.
        let _ = done.send(outcome);
    });
    // The background job stays in the pane's group and ignores the hang-up.
    // It prints `ready` only once its redirection holds the FIFO, and only its
    // death closes it.
    let script = format!(
        "trap '' HUP; {{ printf ready; sleep 30; }} 3>'{}' & wait",
        path.display()
    );
    let mut client = TestClient::create(&paths, sh(&script)).await;
    client.wait_for_text("ready").await;
    // The signal handlers are installed before the socket is bound, so by
    // now the signal cannot kill the process.
    kill_process(getpid(), Signal::TERM).expect("signal ourselves");
    let reason = DetachReason::ServerExiting;
    client.expect(ServerMessage::Detached { reason }).await;
    let outcome = timeout(support::GUARD, finished).await;
    assert_eq!(
        outcome.expect("serve ends").expect("outcome"),
        ServeOutcome::Finished
    );
    server.join().expect("server thread ends");
    let read = timeout(support::GUARD, closed(held)).await;
    assert_eq!(
        read.expect("every writer closes the FIFO")
            .expect("the watcher reports")
            .expect("read the FIFO"),
        0
    );
}
