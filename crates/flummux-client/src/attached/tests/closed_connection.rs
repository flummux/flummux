//! What the server said before it closed the connection decides the outcome,
//! even when the client finds out by failing to send.

use super::*;

type RunResult = Result<AttachOutcome, ClientError>;

/// The server's side of a connection that takes nothing more from the client,
/// as one the server has closed, but still delivers what the server says.
struct Closing {
    says: DuplexStream,
    typist: DuplexStream,
    stop: oneshot::Sender<AttachOutcome>,
}

impl Closing {
    /// Types a key and returns once the client has read it. From then on the
    /// client is bound to find that it cannot send.
    async fn fail_a_send(&mut self) {
        let _ = self.typist.write_all(b"xy").await;
    }

    /// Sends `msgs`, to a client that may have left: its outcome tells.
    async fn say(&mut self, msgs: &[ServerMessage]) {
        for msg in msgs {
            let _ = write_message(&mut self.says, msg).await;
        }
    }
}

/// Runs a client on `terminal` whose every send fails, the request included
/// unless `takes_request`. The connection ends when `script` drops its side.
async fn drive_closing<F, Fut>(terminal: TestTerminal, takes_request: bool, script: F) -> RunResult
where
    F: FnOnce(Closing) -> Fut,
    Fut: Future<Output = ()>,
{
    let (says, heard) = tokio::io::duplex(64 * 1024);
    let (sent, takes) = tokio::io::duplex(64 * 1024);
    // Closed before the client runs, so the request cannot slip in.
    let takes = takes_request.then_some(takes);
    // Room for one key: a second is taken only once the client read the first.
    let (typist, keys) = tokio::io::duplex(1);
    let (_size_tx, size) = watch::channel(Size::new(80, 24));
    let (stop, stop_rx) = oneshot::channel();
    let events = HostEvents {
        size,
        stop: stop_rx,
    };
    let serve = async move {
        if let Some(mut takes) = takes {
            let request = read_message(&mut takes).await.unwrap();
            assert_eq!(request, Some(attach_request()));
        }
        script(Closing { says, typist, stop }).await;
    };
    let conn = tokio::io::join(heard, sent);
    let run = run_attached(conn, attach_request(), keys, terminal, events, GRACE);
    let both = async { tokio::join!(run, serve).0 };
    tokio::time::timeout(Duration::from_secs(10), both)
        .await
        .expect("attach loop hung")
}

/// Runs a client on `terminal` whose first key finds the connection closed,
/// then `script`.
async fn drive_after_a_failed_send<F, Fut>(terminal: TestTerminal, script: F) -> RunResult
where
    F: FnOnce(Closing) -> Fut,
    Fut: Future<Output = ()>,
{
    drive_closing(terminal, true, |mut server| async move {
        server.say(&[attached()]).await;
        server.fail_a_send().await;
        script(server).await;
    })
    .await
}

/// The outcome of a client whose first key finds the connection closed, when
/// the server had sent `last` before closing it.
async fn outcome_of(last: Vec<ServerMessage>) -> RunResult {
    let (terminal, _probe) = TestTerminal::open();
    drive_after_a_failed_send(terminal, |mut server| async move {
        server.say(&last).await;
    })
    .await
}

fn ended(reason: DetachReason) -> ServerMessage {
    ServerMessage::Detached { reason }
}

/// Regression for #272: the failed send was reported as a lost server.
#[tokio::test]
async fn a_failed_send_ends_with_the_reason_the_server_gave() {
    let requested = AttachOutcome::Detached {
        session: "0".into(),
    };
    for (last, expected) in [
        (
            ended(DetachReason::SessionExited),
            AttachOutcome::SessionExited,
        ),
        (
            ended(DetachReason::ServerExiting),
            AttachOutcome::ServerExiting,
        ),
        (detach(), requested),
    ] {
        assert_eq!(outcome_of(vec![hi_frame(), last]).await.unwrap(), expected);
    }
}

#[tokio::test]
async fn a_failed_send_keeps_the_error_that_ended_the_session() {
    let message = "%0 did not start: no such file".to_owned();
    let error = ServerMessage::Error {
        message: message.clone(),
    };
    let last = vec![error, ended(DetachReason::SessionExited)];
    let expected = AttachOutcome::SessionFailed { message };
    assert_eq!(outcome_of(last).await.unwrap(), expected);
}

#[tokio::test]
async fn a_failed_send_with_no_reason_given_is_a_lost_server() {
    let outcome = outcome_of(vec![hi_frame()]).await;
    assert_eq!(outcome.unwrap(), AttachOutcome::LostServer);
}

#[tokio::test]
async fn a_failed_send_still_lets_a_stop_end_the_attachment() {
    let (terminal, _probe) = TestTerminal::open();
    let result = drive_after_a_failed_send(terminal, |mut server| async move {
        let _ = server.stop.send(AttachOutcome::Terminated);
        until_closed(&mut server.says).await;
    })
    .await;
    assert_eq!(result.unwrap(), AttachOutcome::Terminated);
}

#[tokio::test]
async fn a_failed_send_still_lets_a_failed_paint_end_the_attachment() {
    let (terminal, _probe) = TestTerminal::failing_from(1);
    let result = drive_after_a_failed_send(terminal, |mut server| async move {
        server.say(&[hi_frame()]).await;
        until_closed(&mut server.says).await;
    })
    .await;
    assert!(
        matches!(result, Err(ClientError::Io(ref e)) if e.kind() == io::ErrorKind::BrokenPipe),
        "{result:?}"
    );
}

#[tokio::test]
async fn the_end_of_input_after_a_failed_send_is_not_the_outcome() {
    let (terminal, _probe) = TestTerminal::open();
    let result = drive_after_a_failed_send(terminal, |mut server| async move {
        drop(server.typist);
        tokio::task::yield_now().await;
        let last = ended(DetachReason::ServerExiting);
        let _ = write_message(&mut server.says, &last).await;
    })
    .await;
    assert_eq!(result.unwrap(), AttachOutcome::ServerExiting);
}

/// Regression for #272: it was a protocol error.
#[tokio::test]
async fn a_request_that_finds_the_connection_closed_is_a_lost_server() {
    let (terminal, probe) = TestTerminal::open();
    let result = drive_closing(terminal, false, |_server| async {}).await;
    assert_eq!(result.unwrap(), AttachOutcome::LostServer);
    let out = probe.output();
    assert!(out.ends_with("[lost server]\r\n"), "{out:?}");
}

#[tokio::test]
async fn a_request_that_finds_the_connection_closed_ends_with_the_servers_error() {
    let (terminal, _probe) = TestTerminal::open();
    let result = drive_closing(terminal, false, |mut server| async move {
        let message = "server exited".to_owned();
        server.say(&[ServerMessage::Error { message }]).await;
    })
    .await;
    assert!(
        matches!(result, Err(ClientError::Server(ref m)) if m == "server exited"),
        "{result:?}"
    );
}
