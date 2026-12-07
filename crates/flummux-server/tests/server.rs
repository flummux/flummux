//! End-to-end tests: a real server on a temporary socket, real `/bin/sh`
//! panes, and clients speaking the wire protocol.
#![cfg(test)]

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use flummux_protocol::{
    ClientMessage, DetachReason, PROTOCOL_VERSION, ServerMessage, client_handshake,
    ensure_private_dir, write_message,
};
use flummux_server::{ServeOutcome, serve};
use support::{
    FrameState, GUARD, TestClient, TestServer, connect_raw, next_message, options, sh, temp_paths,
};
use tokio::io::AsyncWriteExt;
use tokio::net::UnixStream;
use tokio::time::timeout;

/// Prints `hello` and waits for a line, so the pane stays up.
const HELLO: &str = "printf hello; read _";

/// Starts a server with a session printing `hello`, and a client attached to
/// it that has seen the text.
async fn hello_session() -> (TestServer, TestClient) {
    hello_session_on(TestServer::start()).await
}

/// Like [`hello_session`], on a server already started.
async fn hello_session_on(server: TestServer) -> (TestServer, TestClient) {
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
    let hello = ClientMessage::Hello {
        version: PROTOCOL_VERSION + 1,
    };
    write_message(&mut raw, &hello).await.expect("send hello");
    let reply = next_message(&mut raw).await;
    let mismatch = ServerMessage::VersionMismatch {
        server_version: PROTOCOL_VERSION,
    };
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

/// Types `line` and Enter into the active pane.
async fn type_line(client: &mut TestClient, line: &str) {
    let bytes = format!("{line}\r").into_bytes();
    client.send(&ClientMessage::Input(bytes)).await;
}

/// Types a command that prints `word` without the command line containing it.
async fn print_marker(client: &mut TestClient, word: &str) {
    let (head, tail) = word.split_at(1);
    type_line(client, &format!("printf '{head}%s\\n' {tail}")).await;
}

/// Finds `word` on screen, as `(row, col)` of its first character.
fn find_word(screen: &FrameState, word: &str) -> Option<(u16, u16)> {
    for (row, line) in screen.text().lines().enumerate() {
        if let Some(col) = line.find(word) {
            return Some((u16::try_from(row).ok()?, u16::try_from(col).ok()?));
        }
    }
    None
}

fn all_border(column: &str) -> bool {
    column.chars().all(|c| c == '│')
}

/// Sends the default prefix key and then `key`.
async fn prefixed(client: &mut TestClient, key: char) {
    prefixed_by(client, '\x02', key).await;
}

/// Sends `prefix` and then `key`.
async fn prefixed_by(client: &mut TestClient, prefix: char, key: char) {
    let bytes = format!("{prefix}{key}").into_bytes();
    client.send(&ClientMessage::Input(bytes)).await;
}

/// Splits the active pane left/right and waits for the border to be drawn.
async fn split_with_border(client: &mut TestClient) {
    prefixed(client, '%').await;
    client.wait_until(|s| all_border(&s.column(40))).await;
}

/// Opens a window and waits until the first window's text is gone.
async fn open_window(client: &mut TestClient) {
    open_window_by(client, '\x02').await;
}

/// Opens a window with `prefix` and waits until the first window's text is
/// gone.
async fn open_window_by(client: &mut TestClient, prefix: char) {
    prefixed_by(client, prefix, 'c').await;
    client.wait_until(|s| !s.text().contains("hello")).await;
}

/// Switches window with `key` until the screen shows `shown` and not `hidden`.
async fn switch_window(client: &mut TestClient, key: char, shown: &str, hidden: &str) {
    prefixed(client, key).await;
    let on_screen = |s: &FrameState| s.text().contains(shown) && !s.text().contains(hidden);
    client.wait_until(on_screen).await;
}

/// A `hello` session whose pane has been split left/right.
async fn split_session() -> (TestServer, TestClient) {
    let (server, mut client) = hello_session().await;
    split_with_border(&mut client).await;
    (server, client)
}

/// Checks `hello` is still where the first pane drew it.
fn assert_hello_in_corner(screen: &FrameState) {
    assert_eq!(
        find_word(screen, "hello"),
        Some((0, 0)),
        "{}",
        screen.text()
    );
}

#[tokio::test]
async fn split_shows_both_panes_and_a_border() {
    let (_server, mut client) = split_session().await;
    print_marker(&mut client, "RIGHT").await;
    let screen = client.wait_until(|s| find_word(s, "RIGHT").is_some()).await;
    let (_, col) = find_word(&screen, "RIGHT").expect("marker");
    assert!(col > 40, "marker at column {col}");
    assert_hello_in_corner(&screen);
}

#[tokio::test]
async fn new_window_then_previous_window_restores_screen() {
    let (_server, mut client) = hello_session().await;
    open_window(&mut client).await;
    print_marker(&mut client, "WIN1").await;
    client.wait_for_text("WIN1").await;
    switch_window(&mut client, 'p', "hello", "WIN1").await;
    switch_window(&mut client, 'n', "WIN1", "hello").await;
}

#[tokio::test]
async fn exiting_split_pane_returns_its_space() {
    let (_server, mut client) = split_session().await;
    type_line(&mut client, "exit").await;
    let borderless = |s: &FrameState| !s.column(40).contains('│');
    client.wait_until(borderless).await;
    client.wait_for_text("hello").await;
}

#[tokio::test]
async fn exiting_last_window_pane_falls_back_to_previous_window() {
    let (_server, mut client) = hello_session().await;
    open_window(&mut client).await;
    type_line(&mut client, "exit").await;
    client.wait_for_text("hello").await;
}

#[tokio::test]
async fn serve_uses_configured_prefix() {
    let server = TestServer::start_with(|o| o.prefix = "C-a".into());
    let (_server, mut client) = hello_session_on(server).await;
    open_window_by(&mut client, '\x01').await;
    print_marker(&mut client, "WIN1").await;
    client.wait_for_text("WIN1").await;
    prefixed_by(&mut client, '\x01', 'p').await;
    client
        .wait_until(|s| s.text().contains("hello") && !s.text().contains("WIN1"))
        .await;
}

#[tokio::test]
async fn reload_via_binding() {
    let (dir, paths) = temp_paths();
    let file = dir.path().join("config.toml");
    std::fs::write(&file, "[bindings]\nr = \"source-file\"\n").expect("write the config");
    let server = TestServer::start_from_file(dir, paths, &file);
    let (_server, mut client) = hello_session_on(server).await;
    std::fs::write(
        &file,
        "[options]\nprefix = \"C-a\"\n\n[bindings]\nr = \"source-file\"\n",
    )
    .expect("rewrite the config");
    prefixed(&mut client, 'r').await;
    client.wait_for_redraw().await;
    open_window_by(&mut client, '\x01').await;
}

/// Connects as an agent with no origin pane, sends a command line, and
/// checks the agent is refused with the agent-only error.
async fn agent_refused_a_command(paths: &flummux_protocol::SocketPaths) -> TestClient {
    let mut agent = TestClient::connect(paths).await;
    let hello = ClientMessage::AgentHello {
        origin_pane: None,
        name: None,
    };
    agent.send(&hello).await;
    assert!(matches!(
        agent.recv().await,
        ServerMessage::AgentWelcome { .. }
    ));
    let command = ClientMessage::Command {
        args: vec!["list-sessions".into()],
        pane: None,
    };
    agent.send(&command).await;
    let refusal = ServerMessage::Error {
        message: "an agent connection sends only agent requests".into(),
    };
    assert_eq!(agent.recv().await, refusal);
    agent
}

#[tokio::test]
async fn an_agent_refused_a_command_line_is_still_heard() {
    let (dir, paths) = temp_paths();
    let server = TestServer::start_in(dir, paths.clone());
    let mut agent = agent_refused_a_command(&paths).await;
    let split = ClientMessage::AgentRequest {
        id: 1,
        request: flummux_protocol::AgentRequest::SplitPane {
            pane: None,
            axis: flummux_protocol::SplitAxis::TopBottom,
            command: None,
            cwd: None,
            focus: false,
        },
    };
    agent.send(&split).await;
    assert!(
        matches!(agent.recv().await, ServerMessage::AgentReply { id: 1, .. }),
        "the request after the refused command is read"
    );
    drop(agent);
    assert_eq!(server.finished().await, ServeOutcome::Finished);
}

#[tokio::test]
async fn an_agent_that_leaves_after_a_refused_command_is_forgotten() {
    let (dir, paths) = temp_paths();
    let server = TestServer::start_in(dir, paths.clone());
    drop(agent_refused_a_command(&paths).await);
    assert_eq!(server.finished().await, ServeOutcome::Finished);
}
