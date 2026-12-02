//! A server told to stop must let its connections say goodbye first.
//!
//! Alone in its own test binary because it sends SIGTERM to the whole
//! process, which every server in that process would obey.
#![cfg(test)]
#![expect(
    dead_code,
    reason = "shares the support module with other test binaries"
)]

mod support;

use std::thread;

use flummux_protocol::{DetachReason, ServerMessage};
use flummux_server::{ServeOutcome, serve};
use rustix::process::{Signal, getpid, kill_process};
use support::{TestClient, options, sh, temp_paths};
use tokio::sync::oneshot;
use tokio::time::timeout;

#[tokio::test]
async fn clients_are_told_the_server_is_exiting() {
    let (_dir, paths) = temp_paths();
    let opts = options(&paths);
    // The server gets a runtime of its own that ends when `serve` returns, as
    // in the real binary: the goodbye must be written before `serve` does.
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
    let mut client = TestClient::create(&paths, sh("read _")).await;
    // The signal handlers are installed before the first connection is
    // served, so by now the signal cannot kill the process.
    kill_process(getpid(), Signal::TERM).expect("signal ourselves");
    let reason = DetachReason::ServerExiting;
    client.expect(ServerMessage::Detached { reason }).await;
    let outcome = timeout(support::GUARD, finished).await;
    assert_eq!(
        outcome.expect("serve ends").expect("outcome"),
        ServeOutcome::Finished
    );
    server.join().expect("server thread ends");
}
