//! Connecting to the server and greeting it, once more if it dropped us.
//!
//! A server that decides to exit drops the connections still waiting in its
//! accept backlog without answering them. Nothing but the `Hello` has been
//! sent on such a connection and the server reads requests only after the
//! handshake, so connecting again is safe for every request.

use std::future::Future;
use std::io;

use flummux_protocol::{CodecError, HandshakeError, client_handshake};
use tokio::net::UnixStream;

/// Connects with `connect` and runs the client handshake, and when the server
/// dropped the connection before replying, does both once more.
///
/// Only a connection closed before any reply byte is retried:
/// [`HandshakeError::Closed`], or an I/O error of kind `ConnectionReset`,
/// `ConnectionAborted` or `BrokenPipe`. A failure of `connect` itself and every
/// other handshake failure is returned at once. The result of the second
/// attempt is returned as it is.
///
/// # Errors
///
/// Fails when `connect` fails or the handshake fails.
pub(crate) async fn connect_and_greet<F, Fut>(mut connect: F) -> anyhow::Result<UnixStream>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = anyhow::Result<UnixStream>>,
{
    let mut stream = connect().await?;
    match client_handshake(&mut stream).await {
        Ok(()) => Ok(stream),
        Err(err) if dropped_unanswered(&err) => {
            tracing::debug!(%err, "the server dropped the connection unanswered; connecting again");
            let mut stream = connect().await?;
            client_handshake(&mut stream).await?;
            Ok(stream)
        }
        Err(err) => Err(err.into()),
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
        ),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::path::{Path, PathBuf};

    use anyhow::anyhow;
    use flummux_protocol::{
        ClientMessage, PROTOCOL_VERSION, ServerMessage, read_message, server_handshake,
        write_message,
    };
    use tempfile::TempDir;
    use tokio::net::UnixListener;
    use tokio::task::JoinHandle;

    use super::*;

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
            }
        })
    }

    fn answering_server(path: &Path, reply: Vec<u8>) -> JoinHandle<()> {
        use tokio::io::AsyncWriteExt;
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
        connect_and_greet(|| {
            let path = paths[calls.get()].clone();
            calls.set(calls.get() + 1);
            connect_to(path)
        })
        .await
    }

    async fn retried_once(first: Close) {
        let (_dir, paths) = sockets(2);
        let _first = dropping_server(&paths[0], first);
        let second = live_server(&paths[1]);
        let calls = Cell::new(0);
        greet_paths(&paths, &calls).await.unwrap();
        assert_eq!(calls.get(), 2);
        second.await.unwrap();
    }

    #[tokio::test]
    async fn a_connection_dropped_from_the_backlog_is_retried_once() {
        let (_dir, paths) = sockets(2);
        let backlog = RefCell::new(Some(UnixListener::bind(&paths[0]).unwrap()));
        let second = live_server(&paths[1]);
        let calls = Cell::new(0);
        let result = connect_and_greet(|| {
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
    async fn a_connection_closed_after_the_hello_is_retried_once() {
        retried_once(Close::AfterReading).await;
    }

    #[tokio::test]
    async fn a_connection_reset_unanswered_is_retried_once() {
        retried_once(Close::Unread).await;
    }

    #[tokio::test]
    async fn a_second_drop_is_reported_after_one_retry() {
        let (_dir, paths) = sockets(2);
        let _a = dropping_server(&paths[0], Close::AfterReading);
        let _b = dropping_server(&paths[1], Close::AfterReading);
        let calls = Cell::new(0);
        let err = greet_paths(&paths, &calls).await.unwrap_err();
        assert!(matches!(
            err.downcast_ref::<HandshakeError>(),
            Some(HandshakeError::Closed)
        ));
        assert_eq!(err.to_string(), "connection closed during handshake");
        assert_eq!(calls.get(), 2);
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
        let err = connect_and_greet(|| {
            calls.set(calls.get() + 1);
            async { Err::<UnixStream, _>(anyhow!("no server running on /nowhere")) }
        })
        .await
        .unwrap_err();
        assert_eq!(err.to_string(), "no server running on /nowhere");
        assert_eq!(calls.get(), 1);
    }
}
