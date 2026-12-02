//! End-to-end tests: a real server on a temporary socket, real `/bin/sh`
//! panes, and clients speaking the wire protocol.
#![cfg(test)]

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use flummux_protocol::{
    ClientMessage, DetachReason, ServerMessage, client_handshake, ensure_private_dir, write_message,
};
use flummux_server::{ServeOutcome, serve};
use support::{GUARD, TestClient, TestServer, connect_raw, next_message, options, sh, temp_paths};
use tokio::io::AsyncWriteExt;
use tokio::net::UnixStream;
use tokio::time::timeout;

/// Prints `hello` and waits for a line, so the pane stays up.
const HELLO: &str = "printf hello; read _";

/// Starts a server with a session printing `hello`, and a client attached to
/// it that has seen the text.
async fn hello_session() -> (TestServer, TestClient) {
    let server = TestServer::start();
    let mut client = TestClient::create(&server.paths, sh(HELLO)).await;
    client.wait_for_text("hello").await;
    (server, client)
}

/// Checks a new client can attach to session `0` and sees `hello`.
async fn reattach_sees_hello(server: &TestServer) {
    let mut client = TestClient::attach(&server.paths).await;
    let screen = client.full_frame().await;
    assert!(screen.text().contains("hello"), "{}", screen.text());
}

#[tokio::test]
async fn new_session_shows_command_output() {
    let (server, _client) = hello_session().await;
    // Only the owner may connect, even if the directory were loosened later.
    let mode = std::fs::metadata(&server.paths.socket)
        .expect("socket")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[tokio::test]
async fn detach_and_reattach_shows_same_screen() {
    let (server, mut client) = hello_session().await;
    client.send(&ClientMessage::Input(b"\x02d".to_vec())).await;
    let reason = DetachReason::Requested;
    client.expect(ServerMessage::Detached { reason }).await;
    reattach_sees_hello(&server).await;
}

#[tokio::test]
async fn abrupt_disconnect_keeps_session() {
    let (server, client) = hello_session().await;
    drop(client);
    reattach_sees_hello(&server).await;
}

#[tokio::test]
async fn version_mismatch_is_rejected_cleanly() {
    let server = TestServer::start();
    let mut raw = connect_raw(&server.paths).await;
    let hello = ClientMessage::Hello { version: 999 };
    write_message(&mut raw, &hello).await.expect("send hello");
    let reply = next_message(&mut raw).await;
    let mismatch = ServerMessage::VersionMismatch { server_version: 1 };
    assert_eq!(reply, Some(mismatch));
    assert_eq!(next_message(&mut raw).await, None, "then end of stream");
    TestClient::create(&server.paths, sh(HELLO))
        .await
        .wait_for_text("hello")
        .await;
}

/// Sends `bytes` on a new connection, after the handshake if `handshake`,
/// and checks the server closes it without replying.
async fn rejected(server: &TestServer, handshake: bool, bytes: &[u8]) {
    let mut raw = connect_raw(&server.paths).await;
    if handshake {
        client_handshake(&mut raw).await.expect("handshake");
    }
    raw.write_all(bytes).await.expect("send bytes");
    // Ending our side makes a cut-off message visible at once.
    raw.shutdown().await.expect("shutdown");
    assert_eq!(next_message(&mut raw).await, None, "closed: {bytes:?}");
}

#[tokio::test]
async fn garbage_from_one_client_does_not_affect_another() {
    let server = TestServer::start();
    let mut b = TestClient::create(&server.paths, vec!["/bin/cat".into()]).await;
    rejected(&server, true, &0xFFFF_FFFF_u32.to_be_bytes()).await;
    b.send(&ClientMessage::Input(b"x\n".to_vec())).await;
    b.wait_for_text("x").await;
}

#[tokio::test]
async fn malformed_openings_close_only_that_connection() {
    let (server, mut client) = hello_session().await;
    // A request before `Hello`: a `Resize` (variant 4) of 80x24.
    rejected(&server, false, &[0, 0, 0, 3, 4, 80, 24]).await;
    // A length prefix that ends early, then a garbage body.
    rejected(&server, false, &[0, 0]).await;
    rejected(&server, true, &[0, 0, 0, 2, 0xff, 0xff]).await;
    // The established client is unaffected.
    client.send(&ClientMessage::Input(b"\x02d".to_vec())).await;
    let reason = DetachReason::Requested;
    client.expect(ServerMessage::Detached { reason }).await;
}

/// Ends the `read _` session `client` is attached to, then disconnects.
async fn end_session_and_leave(mut client: TestClient) {
    client.send(&ClientMessage::Input(b"\n".to_vec())).await;
    let reason = DetachReason::SessionExited;
    client.expect(ServerMessage::Detached { reason }).await;
    client.close().await;
}

#[tokio::test]
async fn session_exit_ends_server_and_removes_socket() {
    let server = TestServer::start();
    let client = TestClient::create(&server.paths, sh("read _")).await;
    end_session_and_leave(client).await;
    let socket = server.paths.socket.clone();
    assert_eq!(server.finished().await, ServeOutcome::Finished);
    assert!(!socket.exists(), "socket removed");
}

#[tokio::test]
async fn second_server_exits_when_lock_held() {
    let (server, _client) = hello_session().await;
    let second = timeout(GUARD, serve(options(&server.paths))).await;
    let outcome = second.expect("returns at once").expect("no error");
    assert_eq!(outcome, ServeOutcome::AlreadyRunning);
    reattach_sees_hello(&server).await;
}

/// Leaves something at the socket path with `stale`, then checks a server
/// replaces it.
async fn replaces_stale_socket(stale: impl FnOnce(&Path)) {
    let (dir, paths) = temp_paths();
    let uid = rustix::process::getuid().as_raw();
    ensure_private_dir(&paths.dir, uid).expect("private dir");
    stale(&paths.socket);
    let server = TestServer::start_in(dir, paths);
    TestClient::create(&server.paths, sh(HELLO))
        .await
        .wait_for_text("hello")
        .await;
}

#[tokio::test]
async fn stale_socket_is_replaced() {
    replaces_stale_socket(|socket| std::fs::write(socket, b"").expect("plain file")).await;
}

#[tokio::test]
async fn dead_socket_is_replaced() {
    // A socket nobody listens on, as a crashed server leaves behind.
    let bind = |socket: &Path| drop(std::os::unix::net::UnixListener::bind(socket).expect("bind"));
    replaces_stale_socket(bind).await;
}

#[tokio::test]
async fn pane_sees_flummux_env() {
    let server = TestServer::start();
    let script = r#"printf "%s|%s|%s" "$FLUMMUX_PANE" "$TERM" "$FLUMMUX"; read _"#;
    let mut client = TestClient::create(&server.paths, sh(script)).await;
    let socket = server.paths.socket.display();
    let pid = std::process::id();
    let want = format!("%0|xterm-256color|{socket},{pid}");
    // The line is shorter than the 80 columns of `SIZE`, so it fits on one row.
    client.wait_for_text(&want).await;
}

/// Leaves a connection that has not said `Hello` open while the last
/// registered client's session ends and the client goes away. The silent
/// connection was accepted first, so the server has counted it by the time
/// the second one is up.
async fn last_client_leaves_while_another_connects() -> (TestServer, UnixStream) {
    let server = TestServer::start();
    let late = connect_raw(&server.paths).await;
    let client = TestClient::create(&server.paths, sh("read _")).await;
    end_session_and_leave(client).await;
    (server, late)
}

#[tokio::test]
async fn connection_mid_handshake_keeps_the_server_alive() {
    let (server, late) = last_client_leaves_while_another_connects().await;
    let client = TestClient::handshake(late).await;
    let mut client = TestClient::create_on(client, sh(HELLO)).await;
    client.wait_for_text("hello").await;
    reattach_sees_hello(&server).await;
}

#[tokio::test]
async fn connection_that_never_registers_does_not_hold_the_server() {
    let (server, late) = last_client_leaves_while_another_connects().await;
    drop(late);
    assert_eq!(server.finished().await, ServeOutcome::Finished);
}
