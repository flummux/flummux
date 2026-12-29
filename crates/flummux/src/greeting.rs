//! Connecting to the server and greeting it, again if it dropped us.
//!
//! A server that decides to exit drops the connections still waiting in its
//! accept backlog without answering them. Nothing but the `Hello` has been
//! sent on such a connection and the server reads requests only after the
//! handshake, so connecting again is safe for every request.
//!
//! A server that hangs or is suspended answers nothing either, but its kernel
//! still accepts connections. The client gives up on it after
//! [`ANSWER_LIMIT`], again before it has sent any request.

use std::future::Future;
use std::io;
use std::path::Path;
use std::time::Duration;

use anyhow::bail;
use flummux_protocol::{CodecError, HandshakeError, client_handshake};
use tokio::net::UnixStream;

/// How long a server has to answer the `Hello`: the same time the server gives
/// a client to send it.
const ANSWER_LIMIT: Duration = Duration::from_secs(5);

/// How many connections to try, the first included, before the drop of one is
/// reported. Each drop comes from another server that is exiting.
const MAX_ATTEMPTS: usize = 5;

/// Connects with `connect` and runs the client handshake, and when the server
/// dropped the connection before replying, does both again, for
/// [`MAX_ATTEMPTS`] connections at most. `socket` is the path `connect`
/// connects to; it is only named in the error.
///
/// Only a connection closed before any reply byte is retried:
/// [`HandshakeError::Closed`], or an I/O error of kind `ConnectionReset`,
/// `ConnectionAborted`, `BrokenPipe` or `NotConnected`. macOS gives the last for
/// some writes to a peer that has just closed. A failure of `connect` itself and
/// every other handshake failure is returned at once. The result of the last
/// attempt is returned as it is.
///
/// Each handshake has [`ANSWER_LIMIT`] to itself; the time `connect` takes
/// does not count. A server that has not answered by then is not tried again.
///
/// # Errors
///
/// Fails when `connect` fails, the handshake fails or the server does not
/// answer it in time.
pub(crate) async fn connect_and_greet<F, Fut>(
    socket: &Path,
    mut connect: F,
) -> anyhow::Result<UnixStream>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = anyhow::Result<UnixStream>>,
{
    let mut attempt = 1;
    loop {
        let mut stream = connect().await?;
        match greet(&mut stream, socket).await {
            Ok(()) => return Ok(stream),
            Err(err)
                if attempt < MAX_ATTEMPTS && err.downcast_ref().is_some_and(dropped_unanswered) =>
            {
                tracing::debug!(%err, attempt, "the server dropped the connection unanswered; connecting again");
                attempt += 1;
            }
            Err(err) => return Err(err),
        }
    }
}

/// Runs the client handshake on `stream`, for [`ANSWER_LIMIT`] at most.
///
/// # Errors
///
/// Fails with the [`HandshakeError`] of a handshake that fails, or with an
/// error that names `socket` when the limit is over.
async fn greet(stream: &mut UnixStream, socket: &Path) -> anyhow::Result<()> {
    match tokio::time::timeout(ANSWER_LIMIT, client_handshake(stream)).await {
        Ok(result) => Ok(result?),
        Err(_) => bail!(
            "the server on {} did not answer within {} seconds",
            socket.display(),
            ANSWER_LIMIT.as_secs()
        ),
    }
}

/// Whether the peer closed the connection before sending any reply.
fn dropped_unanswered(err: &HandshakeError) -> bool {
    match err {
        HandshakeError::Closed => true,
        HandshakeError::Codec(CodecError::Io(e)) => matches!(
            e.kind(),
            io::ErrorKind::ConnectionReset
                | io::ErrorKind::ConnectionAborted
                | io::ErrorKind::BrokenPipe
                | io::ErrorKind::NotConnected
        ),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::path::PathBuf;

    use anyhow::anyhow;
    use flummux_protocol::{
        ClientMessage, PROTOCOL_VERSION, ServerMessage, read_message, server_handshake,
        write_message,
    };
    use tempfile::TempDir;
    use tokio::io::AsyncWriteExt;
    use tokio::net::UnixListener;
    use tokio::task::JoinHandle;
    use tokio::time::{Instant, sleep, timeout};

    use super::*;

    /// Only a guard against hangs, on the paused clock.
    const GUARD: Duration = Duration::from_secs(60);

    fn sockets(n: usize) -> (TempDir, Vec<PathBuf>) {
        let dir = tempfile::Builder::new()
            .prefix("fxg")
            .tempdir_in("/tmp")
            .unwrap();
        let paths = (0..n).map(|i| dir.path().join(format!("s{i}"))).collect();
        (dir, paths)
    }

    fn live_server(path: &Path) -> JoinHandle<UnixStream> {
        let listener = UnixListener::bind(path).unwrap();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            server_handshake(&mut stream).await.unwrap();
            stream
        })
    }

    #[derive(Clone, Copy)]
    enum Close {
        AfterReading,
        Unread,
        After(Duration),
    }

    fn dropping_server(path: &Path, how: Close) -> JoinHandle<()> {
        let listener = UnixListener::bind(path).unwrap();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            match how {
                Close::AfterReading => {
                    read_message::<_, ClientMessage>(&mut stream).await.unwrap();
                }
                Close::Unread => stream.readable().await.unwrap(),
                Close::After(delay) => sleep(delay).await,
            }
        })
    }

    fn answering_server(path: &Path, reply: Vec<u8>) -> JoinHandle<()> {
        let listener = UnixListener::bind(path).unwrap();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            read_message::<_, ClientMessage>(&mut stream).await.unwrap();
            stream.write_all(&reply).await.unwrap();
        })
    }

    async fn connect_to(path: PathBuf) -> anyhow::Result<UnixStream> {
        Ok(UnixStream::connect(path).await?)
    }

    async fn greet_paths(paths: &[PathBuf], calls: &Cell<usize>) -> anyhow::Result<UnixStream> {
        connect_and_greet(&paths[0], || {
            let path = paths[calls.get()].clone();
            calls.set(calls.get() + 1);
            connect_to(path)
        })
        .await
    }

    /// How greeting a scripted server went.
    struct Greeted {
        socket: PathBuf,
        result: anyhow::Result<UnixStream>,
        /// Counted from before the first connect.
        elapsed: Duration,
        /// How often `connect` was called.
        calls: usize,
    }

    /// Greets a server that accepts one connection and hands it to `script`.
    /// Connecting to it takes `connecting`.
    async fn greet_scripted<S, Fut>(connecting: Duration, script: S) -> Greeted
    where
        S: FnOnce(UnixStream) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let (_dir, mut paths) = sockets(1);
        let socket = paths.remove(0);
        let listener = UnixListener::bind(&socket).unwrap();
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            script(stream).await;
            drop(listener);
        });
        let calls = Cell::new(0);
        let start = Instant::now();
        let greeting = connect_and_greet(&socket, || {
            calls.set(calls.get() + 1);
            let path = socket.clone();
            async move {
                sleep(connecting).await;
                connect_to(path).await
            }
        });
        let result = timeout(GUARD, greeting)
            .await
            .expect("the client gives up by itself");
        Greeted {
            result,
            elapsed: start.elapsed(),
            calls: calls.get(),
            socket,
        }
    }

    /// Asserts that `result` is the timeout error for `socket`.
    fn assert_gave_up_on(socket: &Path, result: anyhow::Result<UnixStream>) {
        let err = result.unwrap_err();
        assert_eq!(
            format!("{err:#}"),
            format!(
                "the server on {} did not answer within 5 seconds",
                socket.display()
            )
        );
    }

    /// Greets a server that runs `script` and never completes an answer.
    async fn given_up_on_after_the_limit<S, Fut>(script: S)
    where
        S: FnOnce(UnixStream) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let greeted = greet_scripted(Duration::ZERO, script).await;
        assert_gave_up_on(&greeted.socket, greeted.result);
        assert_eq!(greeted.elapsed, Duration::from_secs(5));
        assert_eq!(greeted.calls, 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_server_that_never_answers_is_given_up_on() {
        given_up_on_after_the_limit(|stream| async move {
            let _open = stream;
            std::future::pending::<()>().await;
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn an_answer_a_byte_at_a_time_does_not_extend_the_limit() {
        given_up_on_after_the_limit(|mut stream| async move {
            let mut written = stream.write_all(&[0, 0, 0, 200]).await;
            while written.is_ok() {
                sleep(Duration::from_secs(1)).await;
                written = stream.write_all(&[0]).await;
            }
        })
        .await;
    }

    /// Completes the server's side of the handshake after `delay`.
    async fn answer_after(delay: Duration, mut stream: UnixStream) {
        sleep(delay).await;
        server_handshake(&mut stream).await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn an_answer_just_inside_the_limit_is_accepted() {
        let late = ANSWER_LIMIT.checked_sub(Duration::from_millis(1)).unwrap();
        let greeted = greet_scripted(Duration::ZERO, move |s| answer_after(late, s)).await;
        greeted.result.unwrap();
        assert_eq!(greeted.elapsed, late);
    }

    #[tokio::test(start_paused = true)]
    async fn connecting_does_not_count_towards_the_limit() {
        let script = |stream| answer_after(ANSWER_LIMIT / 2, stream);
        let greeted = greet_scripted(ANSWER_LIMIT * 2, script).await;
        greeted.result.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_silent_server_after_a_dropped_connection_is_given_up_on() {
        let (_dir, paths) = sockets(2);
        let _first = dropping_server(&paths[0], Close::After(Duration::from_secs(3)));
        let _silent = UnixListener::bind(&paths[1]).unwrap();
        let calls = Cell::new(0);
        let start = Instant::now();
        let result = timeout(GUARD, greet_paths(&paths, &calls))
            .await
            .expect("the client gives up by itself");
        assert_gave_up_on(&paths[0], result);
        assert_eq!(calls.get(), 2);
        assert_eq!(start.elapsed(), Duration::from_secs(8));
    }

    /// Greets servers that drop the connection as `drops` says, one each, and
    /// then one that answers: that one is reached.
    async fn retried_after(drops: &[Close]) {
        let (_dir, paths) = sockets(drops.len() + 1);
        let _dropping: Vec<_> = paths
            .iter()
            .zip(drops)
            .map(|(path, how)| dropping_server(path, *how))
            .collect();
        let last = live_server(&paths[drops.len()]);
        let calls = Cell::new(0);
        greet_paths(&paths, &calls).await.unwrap();
        assert_eq!(calls.get(), paths.len());
        last.await.unwrap();
    }

    #[tokio::test]
    async fn a_connection_dropped_from_the_backlog_is_retried_once() {
        let (_dir, paths) = sockets(2);
        let backlog = RefCell::new(Some(UnixListener::bind(&paths[0]).unwrap()));
        let second = live_server(&paths[1]);
        let calls = Cell::new(0);
        let result = connect_and_greet(&paths[0], || {
            let path = paths[calls.get()].clone();
            calls.set(calls.get() + 1);
            let backlog = &backlog;
            async move {
                let stream = UnixStream::connect(path).await?;
                backlog.borrow_mut().take();
                Ok(stream)
            }
        })
        .await;
        result.unwrap();
        assert_eq!(calls.get(), 2);
        second.await.unwrap();
    }

    #[tokio::test]
    async fn a_client_dropped_unanswered_reaches_the_next_server() {
        let drops: [&[Close]; 4] = [
            &[Close::AfterReading],
            &[Close::Unread],
            &[Close::AfterReading, Close::Unread],
            &[Close::AfterReading; MAX_ATTEMPTS - 1],
        ];
        for drops in drops {
            retried_after(drops).await;
        }
    }

    #[tokio::test]
    async fn a_drop_of_the_last_attempt_is_reported() {
        let (_dir, paths) = sockets(MAX_ATTEMPTS);
        let _dropping: Vec<_> = paths
            .iter()
            .map(|path| dropping_server(path, Close::AfterReading))
            .collect();
        let calls = Cell::new(0);
        let err = greet_paths(&paths, &calls).await.unwrap_err();
        assert!(matches!(
            err.downcast_ref::<HandshakeError>(),
            Some(HandshakeError::Closed)
        ));
        assert_eq!(err.to_string(), "connection closed during handshake");
        assert_eq!(calls.get(), 5);
    }

    #[tokio::test]
    async fn a_connect_that_fails_after_a_drop_is_not_retried() {
        let (_dir, paths) = sockets(2);
        let _first = dropping_server(&paths[0], Close::AfterReading);
        let calls = Cell::new(0);
        let err = greet_paths(&paths, &calls).await.unwrap_err();
        let kind = err.downcast_ref::<io::Error>().unwrap().kind();
        assert_eq!(kind, io::ErrorKind::NotFound);
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn every_error_of_a_dropped_connection_is_known() {
        let failed = |kind: io::ErrorKind| HandshakeError::Codec(CodecError::Io(kind.into()));
        for kind in [
            io::ErrorKind::ConnectionReset,
            io::ErrorKind::ConnectionAborted,
            io::ErrorKind::BrokenPipe,
            io::ErrorKind::NotConnected,
        ] {
            assert!(dropped_unanswered(&failed(kind)), "{kind}");
        }
        assert!(!dropped_unanswered(&failed(
            io::ErrorKind::PermissionDenied
        )));
    }

    async fn encoded(message: &ServerMessage) -> Vec<u8> {
        let mut buf = Vec::new();
        write_message(&mut buf, message).await.unwrap();
        buf
    }

    #[tokio::test]
    async fn answers_are_not_retried() {
        type Check = fn(&HandshakeError) -> bool;
        let cases: Vec<(Vec<u8>, Check)> = vec![
            (
                encoded(&ServerMessage::VersionMismatch {
                    server_version: PROTOCOL_VERSION + 1,
                })
                .await,
                |e| {
                    matches!(e, HandshakeError::VersionMismatch { ours: PROTOCOL_VERSION, theirs }
                        if *theirs == PROTOCOL_VERSION + 1)
                },
            ),
            (
                encoded(&ServerMessage::Error {
                    message: "refused".to_owned(),
                })
                .await,
                |e| matches!(e, HandshakeError::Unexpected),
            ),
            (vec![0, 0, 0, 3, 0xff, 0xff, 0xff], |e| {
                matches!(e, HandshakeError::Codec(CodecError::Decode(_)))
            }),
            (vec![0, 0], |e| {
                matches!(e, HandshakeError::Codec(CodecError::Truncated))
            }),
        ];
        for (reply, check) in cases {
            let (_dir, paths) = sockets(1);
            let _server = answering_server(&paths[0], reply);
            let calls = Cell::new(0);
            let err = greet_paths(&paths, &calls).await.unwrap_err();
            let handshake = err.downcast_ref::<HandshakeError>().unwrap();
            assert!(check(handshake), "{handshake:?}");
            assert_eq!(calls.get(), 1);
        }
    }

    #[tokio::test]
    async fn a_failed_connect_is_not_retried() {
        let calls = Cell::new(0);
        let err = connect_and_greet(Path::new("/nowhere"), || {
            calls.set(calls.get() + 1);
            async { Err::<UnixStream, _>(anyhow!("no server running on /nowhere")) }
        })
        .await
        .unwrap_err();
        assert_eq!(err.to_string(), "no server running on /nowhere");
        assert_eq!(calls.get(), 1);
    }
}
