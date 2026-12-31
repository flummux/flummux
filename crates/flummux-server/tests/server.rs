//! End-to-end tests: a real server on a temporary socket, real `/bin/sh`
//! panes, and clients speaking the wire protocol.
#![cfg(test)]

mod fifo;
mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use fifo::{closed, fifo, reading_end};
use flummux_config::{NotificationWhen, RemainOnExit, Status};
use flummux_protocol::{
    AgentReply, AgentRequest, ClientMessage, DetachReason, MouseReport, PROTOCOL_VERSION, PanesOf,
    ReportedState, ServerMessage, SplitAxis, client_handshake, ensure_private_dir, write_message,
};
use flummux_server::{ServeOutcome, serve};
use support::{
    FrameState, GUARD, TestClient, TestServer, connect_raw, next_message, options, sh, temp_paths,
};
use tempfile::TempDir;
use tokio::io::AsyncWriteExt;
use tokio::net::{UnixSocket, UnixStream};
use tokio::sync::oneshot;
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

/// Detaches `client` from session `0` with the prefix and `d`.
async fn detach_by_key(client: &mut TestClient) {
    client.send(&ClientMessage::Input(b"\x02d".to_vec())).await;
    let reason = DetachReason::Requested {
        session: "0".into(),
    };
    client.expect(ServerMessage::Detached { reason }).await;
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
    detach_by_key(&mut client).await;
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
    detach_by_key(&mut client).await;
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
    // A socket nobody listens on, as a crashed server leaves behind. It must
    // never have listened: a child that another test is starting holds a copy
    // of every descriptor until its `exec`, and so keeps a listener closed
    // here accepting connections.
    let bind = |path: &Path| {
        let socket = UnixSocket::new_stream().expect("a stream socket");
        socket.bind(path).expect("bind");
    };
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

/// A `hello` session whose pane has been split left/right, with the status
/// bar off so that a column of the border is a column of the terminal.
async fn split_session() -> (TestServer, TestClient) {
    let server = TestServer::start_with(|o| o.status = Status::Off);
    let (server, mut client) = hello_session_on(server).await;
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
    agent.send(&agent_hello(None)).await;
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
        request: AgentRequest::SplitPane {
            pane: None,
            axis: SplitAxis::TopBottom,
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

/// How many reads the agent sends without reading a reply: twice the
/// replies an outbox holds.
const UNREAD: u64 = 128;

/// What a capture of a pane the agent did not create is refused with.
const NOT_YOURS: &str = "pane.read denied: agents may not read a pane they did not create \
                         unless allowed in [agents] allow";

/// Connects and says hello from `origin`, welcomed as agent `agent`.
async fn agent(server: &TestServer, origin: Option<u32>, agent: u64) -> TestClient {
    let mut client = TestClient::connect(&server.paths).await;
    client.send(&agent_hello(origin)).await;
    assert_eq!(client.recv().await, ServerMessage::AgentWelcome { agent });
    client
}

/// An agent's hello from a bridge started in `origin`.
fn agent_hello(origin: Option<u32>) -> ClientMessage {
    ClientMessage::AgentHello {
        origin_pane: origin,
        name: None,
    }
}

/// Sends request `id`, asking for `request`.
async fn send(client: &mut TestClient, id: u64, request: AgentRequest) {
    let msg = ClientMessage::AgentRequest { id, request };
    client.send(&msg).await;
}

/// The result of the next message, which must be the reply to request
/// `id`.
async fn reply(client: &mut TestClient, id: u64) -> Result<AgentReply, String> {
    match client.recv().await {
        ServerMessage::AgentReply { id: got, result } if got == id => result,
        other => panic!("the reply to request {id}, got {other:?}"),
    }
}

/// Sends request `id`, asking for `request`, and returns its result.
async fn ask(
    client: &mut TestClient,
    id: u64,
    request: AgentRequest,
) -> Result<AgentReply, String> {
    send(client, id, request).await;
    reply(client, id).await
}

/// Asks for every session as request `id` and checks it is answered.
async fn lists_sessions(client: &mut TestClient, id: u64) {
    let listed = ask(client, id, AgentRequest::ListSessions).await;
    assert!(
        matches!(listed, Ok(AgentReply::Sessions { .. })),
        "{listed:?}"
    );
}

/// A capture of `pane`, from `start` (`None` is the start of the history)
/// to the bottom of the screen.
fn capture(pane: Option<u32>, start: Option<i32>) -> AgentRequest {
    AgentRequest::CapturePane {
        pane,
        start,
        end: None,
        styles: false,
    }
}

#[tokio::test]
async fn an_agent_read_is_answered_whatever_its_answer() {
    let server = TestServer::start();
    let _person = TestClient::create(&server.paths, sh("printf ready; read _")).await;
    let mut inside = agent(&server, Some(0), 0).await;
    lists_sessions(&mut inside, 1).await;
    let denied = Err(NOT_YOURS.to_owned());
    assert_eq!(ask(&mut inside, 2, capture(Some(0), Some(0))).await, denied);
    assert_eq!(
        ask(&mut inside, 3, capture(Some(99), Some(0))).await,
        denied
    );
    let window = AgentRequest::ListPanes {
        scope: PanesOf::Window(Some(99)),
    };
    let missing = Err("can't find window: @99".to_owned());
    assert_eq!(ask(&mut inside, 4, window).await, missing);
    lists_sessions(&mut inside, 5).await;

    let mut outside = agent(&server, None, 1).await;
    let unaimed = Err("no target pane: this agent was not started inside a pane".to_owned());
    assert_eq!(ask(&mut outside, 1, capture(None, Some(0))).await, unaimed);
    lists_sessions(&mut outside, 2).await;

    let mut stranger = TestClient::connect(&server.paths).await;
    let early = ask(&mut stranger, 1, AgentRequest::ListSessions).await;
    assert_eq!(early, Err("not an agent: send AgentHello first".to_owned()));
    stranger.send(&agent_hello(None)).await;
    let welcome = ServerMessage::AgentWelcome { agent: 2 };
    assert_eq!(stranger.recv().await, welcome);
}

/// A script that prints the numbers 0 to 999, each as a 79-digit line,
/// then `ready`, and waits.
fn numbered_lines() -> Vec<String> {
    sh(
        "i=0; while [ $i -lt 1000 ]; do printf '%079d\\n' $i; i=$((i+1)); done; printf ready; read _",
    )
}

/// Runs `list-sessions` from a new command-line client and checks it
/// succeeds.
async fn command_line_lists(server: &TestServer) {
    let mut cli = TestClient::connect(&server.paths).await;
    let command = ClientMessage::Command {
        args: vec!["list-sessions".to_owned()],
        pane: None,
    };
    cli.send(&command).await;
    match cli.recv().await {
        ServerMessage::CommandResult { error: None, .. } => {}
        other => panic!("list-sessions: {other:?}"),
    }
}

/// Checks `result` is a capture of the pane [`numbered_lines`] runs in,
/// from the start of its history.
fn captured_every_line(result: Result<AgentReply, String>) {
    let Ok(AgentReply::Captured { text }) = result else {
        panic!("a capture: {result:?}");
    };
    assert_eq!(text.lines().next(), Some("0".repeat(79).as_str()));
    assert!(text.contains("ready"), "the whole history and screen");
}

/// An agent that writes many captures without reading a reply holds at
/// most one in the server. The command line's `list-sessions` round trip
/// comes before the agent reads anything, to give the server time to
/// handle what the agent has already written: by the time the result
/// arrives, a reader that did not wait for each reply would have passed on
/// far more captures than the agent's outbox holds, and the agent would be
/// dropped.
#[tokio::test]
async fn an_agent_that_does_not_read_its_replies_holds_one_at_a_time() {
    let server = TestServer::start();
    let mut person = TestClient::create(&server.paths, sh("read _")).await;
    let mut reader = agent(&server, Some(0), 0).await;
    person
        .expect(ServerMessage::HostModes {
            mouse: MouseReport::Off,
            focus_events: true,
        })
        .await;
    let split = AgentRequest::SplitPane {
        pane: Some(0),
        axis: SplitAxis::TopBottom,
        command: Some(numbered_lines()),
        cwd: None,
        focus: false,
    };
    let created = ask(&mut reader, 1000, split).await;
    assert_eq!(created, Ok(AgentReply::PaneCreated { pane: 1 }));
    person.wait_for_text("ready").await;

    for id in 1..=UNREAD {
        send(&mut reader, id, capture(Some(1), None)).await;
    }
    command_line_lists(&server).await;
    for id in 1..=UNREAD {
        captured_every_line(reply(&mut reader, id).await);
    }
    lists_sessions(&mut reader, UNREAD + 1).await;
}

#[tokio::test]
async fn a_program_that_outlives_its_dead_pane_loses_its_terminal() {
    let server = TestServer::start_with(|o| o.remain_on_exit = RemainOnExit::On);
    let dir = tempfile::tempdir().expect("tempdir");
    let path = fifo(dir.path());
    let held = reading_end(&path);
    // The shell opens the FIFO before it starts the job, so the job holds it
    // from its first moment, and only its end closes it: when its read of the
    // terminal ends, as it ignores the hang-up.
    let script = format!(
        "exec 3>'{}' 4<&0; trap '' HUP; cat <&4 & exit 0",
        path.display()
    );
    let mut client = TestClient::create(&server.paths, sh(&script)).await;
    client.wait_for_text("Pane is dead (status 0)").await;
    let read = timeout(GUARD, closed(held)).await;
    read.expect("the job ends")
        .expect("the watcher reports")
        .expect("read the FIFO");
}

/// Everything written to the FIFO at `path` until its writer is gone. The
/// open waits for a writer, so a thread of its own does the reading: one
/// left blocked by a failed test holds nothing up.
async fn written_to(path: PathBuf) -> String {
    let (tx, rx) = oneshot::channel();
    std::thread::spawn(move || tx.send(std::fs::read_to_string(path)));
    let read = timeout(GUARD, rx).await.expect("the FIFO is written to");
    read.expect("the reader reports").expect("read the FIFO")
}

/// A server whose notification command writes its arguments, the first of
/// which is `$(a)`, to the FIFO at the path returned, whatever has focus, with
/// programs allowed to notify if `allow_programs`. The FIFO is in the
/// directory returned.
fn notifying_server(allow_programs: bool) -> (TestServer, PathBuf, TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = fifo(dir.path());
    let script = format!("printf '%s|' \"$@\" > '{}'", path.display());
    let command = ["/bin/sh", "-c", &script, "sh", "$(a)"].map(str::to_owned);
    let server = TestServer::start_with(|o| {
        o.notifications.command = command.to_vec();
        o.notifications.allow_programs = allow_programs;
        o.notifications.when = NotificationWhen::Always;
    });
    (server, path, dir)
}

#[tokio::test]
async fn the_notification_command_runs_with_the_title_and_text() {
    let (server, path, _dir) = notifying_server(false);
    let _person = TestClient::create(&server.paths, sh("read _")).await;
    let mut agent = agent(&server, Some(0), 0).await;
    let waits = AgentRequest::ReportState {
        state: ReportedState::Waiting,
    };
    assert_eq!(ask(&mut agent, 1, waits).await, Ok(AgentReply::Done));
    let printed = written_to(path).await;
    assert_eq!(printed, "$(a)|An agent waits for you|agent 0 in 0:0|");
}

#[tokio::test]
async fn a_programs_notification_reaches_the_command_as_arguments() {
    let (server, path, _dir) = notifying_server(true);
    let prints = "printf '\\033]777;notify;$(b);c\\007'; read _";
    let _person = TestClient::create(&server.paths, sh(prints)).await;
    let printed = written_to(path).await;
    assert_eq!(
        printed,
        "$(a)|A program notifies you|program in 0:0: $(b): c|"
    );
}
