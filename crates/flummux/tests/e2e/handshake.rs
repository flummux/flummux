//! The handshake against a real server: a client of another protocol
//! version is refused cleanly and the server keeps serving.

use flummux_protocol::{
    ClientMessage, PROTOCOL_VERSION, ServerMessage, read_message, write_message,
};
use tokio::net::UnixStream;
use tokio::time::timeout;

use crate::harness::{GUARD, Harness, READY_THEN_CAT};

/// The next message the server sends on `stream`, or `None` once it has
/// closed it.
async fn next_message(stream: &mut UnixStream) -> Option<ServerMessage> {
    timeout(GUARD, read_message(stream))
        .await
        .expect("the server answers in time")
        .expect("read the server's message")
}

#[tokio::test]
async fn a_client_of_the_previous_protocol_is_refused_and_the_server_keeps_serving() {
    let h = Harness::new("hs-old");
    h.new_detached_session("work", READY_THEN_CAT).await;
    let mut stream = UnixStream::connect(h.socket_path())
        .await
        .expect("connect to the server");
    let hello = ClientMessage::Hello {
        version: PROTOCOL_VERSION - 1,
    };
    write_message(&mut stream, &hello).await.expect("say hello");
    let refusal = ServerMessage::VersionMismatch {
        server_version: PROTOCOL_VERSION,
    };
    assert_eq!(next_message(&mut stream).await, Some(refusal));
    assert_eq!(next_message(&mut stream).await, None);

    assert_eq!(h.script_ok(&["has-session", "-t", "work"]).await, "");
    h.script_ok(&["kill-server"]).await;
    h.server_exits().await;
}
