//! Starting a server that cannot start yet, or at all, or that nobody comes
//! to.

use std::fs::{File, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::process::{ExitStatus, Output};

use rustix::fs::{FlockOperation, flock};
use tokio::process::Child;
use tokio::time::timeout;

use crate::harness::{GUARD, Harness, NEW_DETACHED, READY_THEN_CAT};

/// The arguments a client starts a server with.
const STARTED: &[&str] = &["server", "--starter-on-stdin"];

/// Runs [`NEW_DETACHED`] while the test holds the server's lock, as a server
/// that is shutting down does, and frees the lock once a server that was
/// started has found it held.
async fn new_while_the_name_is_held(h: &Harness) -> Output {
    let held = File::create(h.lock_path()).expect("create the lock file");
    flock(&held, FlockOperation::NonBlockingLockExclusive).expect("take the lock");
    let release = async {
        h.server_logs("a server is already running").await;
        drop(held);
    };
    let (out, ()) = tokio::join!(h.script(NEW_DETACHED), release);
    out
}

#[tokio::test]
async fn a_start_during_a_shutdown_waits_for_the_name() {
    let h = Harness::new("st1");
    let out = new_while_the_name_is_held(&h).await;
    assert!(out.status.success(), "{out:?}");
    assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{out:?}");
    h.end_with_only_session("0").await;
}

#[tokio::test]
async fn the_config_warning_is_printed_once_however_many_starts_it_takes() {
    let h = Harness::new("st2");
    h.write_default_config("[agents]\nallow = [\"pane.focus\"]\n");
    let out = new_while_the_name_is_held(&h).await;
    assert!(out.status.success(), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(stderr.matches("flummux: warning: ").count(), 1, "{stderr}");
    h.end_with_only_session("0").await;
}

#[tokio::test]
async fn a_client_dropped_by_two_exiting_servers_starts_one() {
    let h = Harness::new("st13");
    let listener = h.fake_server();
    let exiting = tokio::spawn(async move {
        let first = listener.accept().await.expect("accept a connection");
        drop(first);
        let second = listener.accept().await.expect("accept another");
        // An exiting server closes its listener first, so that no third
        // connection reaches it.
        drop(listener);
        drop(second);
    });
    let (status, stderr) = h.run_to_end(NEW_DETACHED).await;
    assert!(status.success() && stderr.is_empty(), "{status}: {stderr}");
    exiting.await.expect("both connections were dropped");
    h.end_with_only_session("0").await;
}

#[tokio::test]
async fn a_server_that_cannot_start_is_reported_and_logs_why() {
    let h = Harness::new("st3");
    std::fs::create_dir(h.lock_path()).expect("put a directory where the lock goes");
    let (status, stderr) = h.run_to_end(NEW_DETACHED).await;
    assert_eq!(status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("the server did not start (exit status: 1); see "),
        "{stderr}"
    );
    let log = h.server_log();
    assert!(log.contains("ERROR"), "{log}");
    assert!(
        log.contains("cannot take the server lock: Is a directory"),
        "{log}"
    );
}

#[tokio::test]
async fn an_unsafe_socket_directory_is_reported_before_a_start() {
    let h = Harness::new("st4");
    let dir = h.lock_path().parent().expect("a directory").to_owned();
    std::fs::set_permissions(&dir, Permissions::from_mode(0o755)).expect("open the directory up");
    let (status, stderr) = h.run_to_end(NEW_DETACHED).await;
    assert_eq!(status.code(), Some(1), "{stderr}");
    let why = format!("flummux: {} is too permissive (mode 755)\n", dir.display());
    assert_eq!(stderr, why);
    let files = std::fs::read_dir(&dir).expect("list it").count();
    assert_eq!(files, 0, "no server was started");
}

#[tokio::test]
async fn a_server_run_on_a_bad_config_refuses_and_logs_why() {
    let h = Harness::new("st5");
    h.write_default_config("[options]\nprefx = 1\n");
    let (status, stderr) = h.run_to_end(&["server"]).await;
    assert_eq!(status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("prefx"), "{stderr}");
    let log = h.server_log();
    assert!(log.contains("ERROR") && log.contains("prefx"), "{log}");
    assert!(!h.socket_path().exists(), "nothing was served");
}

#[tokio::test]
async fn a_running_server_is_used_without_reading_the_config() {
    let h = Harness::new("st6");
    h.new_detached_session("first", READY_THEN_CAT).await;
    h.write_default_config("[options]\nprefx = 1\n");
    let (status, stderr) = h.run_to_end(NEW_DETACHED).await;
    assert!(status.success(), "{stderr}");
    assert_eq!(stderr, "");
    h.stop_server().await;
}

#[tokio::test]
async fn dash_l_starts_the_server_it_names_even_from_that_servers_own_pane() {
    let h = Harness::new("st7");
    let gone = format!("{},1", h.socket_path().display());
    let pane = [("FLUMMUX", gone.as_str()), ("FLUMMUX_PANE", "%0")];
    let (status, stderr) = h.run_to_end_with(NEW_DETACHED, &pane).await;
    assert!(status.success() && stderr.is_empty(), "{status}: {stderr}");
    h.end_with_only_session("0").await;
}

/// How `server` ended, once it has.
async fn ended(mut server: Child) -> ExitStatus {
    let ended = timeout(GUARD, server.wait()).await;
    ended.expect("exits in time").expect("wait for flummux")
}

/// A client that raced others to start the server left its own behind, which
/// took the name once the server that won was gone, and served nobody forever.
#[tokio::test]
async fn a_server_whose_starter_is_gone_does_not_serve() {
    let h = Harness::new("st8");
    let (stdin, held) = std::io::pipe().expect("create a pipe");
    drop(held);
    let status = ended(h.start_server(STARTED, stdin)).await;
    assert!(status.success(), "{status}: {}", h.server_log());
    let log = h.server_log();
    assert!(!log.contains("listening"), "{log}");
    assert!(!h.socket_path().exists());
}

#[tokio::test]
async fn a_server_whose_starter_goes_once_it_listens_ends() {
    let h = Harness::new("st9");
    let (stdin, held) = std::io::pipe().expect("create a pipe");
    let server = h.start_server(STARTED, stdin);
    h.server_logs("listening").await;
    drop(held);
    let status = ended(server).await;
    assert!(status.success(), "{status}: {}", h.server_log());
    assert!(!h.socket_path().exists());
}

#[tokio::test]
async fn a_server_whose_starter_goes_without_greeting_it_ends() {
    let h = Harness::new("st10");
    let (stdin, held) = std::io::pipe().expect("create a pipe");
    let server = h.start_server(STARTED, stdin);
    h.server_logs("listening").await;
    let starter = UnixStream::connect(h.socket_path()).expect("connect");
    drop((held, starter));
    let status = ended(server).await;
    assert!(status.success(), "{status}: {}", h.server_log());
}

/// Checks that `server`, which nobody has come to, is still the one that
/// serves, then stops it.
async fn still_serves(h: &Harness, mut server: Child) {
    h.new_detached_session("first", READY_THEN_CAT).await;
    assert_eq!(h.server_log().matches("server starting").count(), 1);
    assert!(server.try_wait().expect("look at the server").is_none());
    h.stop_server().await;
}

#[tokio::test]
async fn a_server_started_by_hand_runs_on_while_it_is_empty() {
    let h = Harness::new("st11");
    let (stdin, held) = std::io::pipe().expect("create a pipe");
    drop(held);
    let server = h.start_server(&["server"], stdin);
    h.server_logs("listening").await;
    still_serves(&h, server).await;
}

#[tokio::test]
async fn a_server_that_cannot_watch_its_starter_runs_on() {
    let h = Harness::new("st12");
    let null = File::open("/dev/null").expect("open it");
    let server = h.start_server(STARTED, null);
    h.server_logs("cannot watch the client that started this server")
        .await;
    still_serves(&h, server).await;
}
