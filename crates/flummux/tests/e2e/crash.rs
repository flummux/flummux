//! A server that crashes says why in its log.

use std::process::Stdio;

use crate::harness::{Harness, NEW_DETACHED, closed_reader, full_pipe};

/// Makes tokio panic as the process builds its runtime, once its log is open.
const CRASH: (&str, &str) = ("TOKIO_WORKER_THREADS", "0");
const MESSAGE: &str = "\"TOKIO_WORKER_THREADS\" cannot be set to 0";

#[tokio::test]
async fn a_crashing_server_logs_the_panic_and_where_it_was() {
    let h = Harness::new("cr1");
    let (status, stderr) = h.run_to_end_with(&["server"], &[CRASH]).await;
    let log = h.server_log();
    assert!(
        log.contains("ERROR flummux_server: thread 'main' panicked at "),
        "{log}"
    );
    assert!(log.contains(MESSAGE), "{log}");
    let (_, backtrace) = log
        .split_once("stack backtrace:\n")
        .expect("the log has a backtrace");
    assert!(backtrace.contains("flummux::main"), "{log}");
    assert_eq!(status.code(), Some(101), "{status}");
    assert!(stderr.contains(MESSAGE), "{stderr}");
}

#[tokio::test]
async fn a_log_filter_for_the_server_keeps_the_panic() {
    let h = Harness::new("cr2");
    let filter = ("FLUMMUX_LOG", "flummux_server=warn");
    h.run_to_end_with(&["server"], &[CRASH, filter]).await;
    let log = h.server_log();
    assert!(log.contains(MESSAGE), "{log}");
}

/// Crashes a server that can write neither to its log nor to `stderr`, and
/// checks that it still ends as a crash does.
async fn crashes_with_no_record(socket: &str, stderr: Stdio) {
    let h = Harness::new(socket);
    let (status, _) = h.run_unable_to_log(&["server"], &[CRASH], stderr).await;
    assert_eq!(h.server_log(), "", "writes to the log fail");
    assert_eq!(status.code(), Some(101), "{status}");
}

#[tokio::test]
async fn a_crash_that_nothing_can_record_still_ends_the_server() {
    crashes_with_no_record("cr4", closed_reader()).await;
}

#[tokio::test]
async fn a_crash_the_log_cannot_take_is_recorded_on_stderr() {
    let h = Harness::new("cr5");
    let (status, stderr) = h
        .run_unable_to_log(&["server"], &[CRASH], Stdio::piped())
        .await;
    assert_eq!(h.server_log(), "", "writes to the log fail");
    assert!(stderr.contains("INFO flummux: server starting"), "{stderr}");
    let (_, record) = stderr
        .split_once("ERROR flummux_server: thread 'main' panicked at ")
        .expect("the record is on stderr");
    assert!(record.contains("stack backtrace:\n"), "{stderr}");
    assert_eq!(stderr.matches(MESSAGE).count(), 1, "{stderr}");
    assert_eq!(status.code(), Some(101), "{status}");
}

#[tokio::test]
async fn a_crash_with_a_stderr_that_nobody_reads_still_ends_the_server() {
    let (_unread, stderr) = full_pipe();
    crashes_with_no_record("cr6", stderr).await;
}

#[tokio::test]
async fn a_client_that_cannot_log_says_nothing_on_stderr() {
    let h = Harness::new("cr7");
    h.script_ok(NEW_DETACHED).await;
    let everything = ("FLUMMUX_LOG", "trace");
    let (status, stderr) = h.run_to_end_with(NEW_DETACHED, &[everything]).await;
    assert!(status.success(), "{status}: {stderr}");
    let log = h.server_log();
    assert!(log.contains("TRACE"), "a client logs at this level: {log}");
    let (status, stderr) = h
        .run_unable_to_log(NEW_DETACHED, &[everything], Stdio::piped())
        .await;
    assert!(status.success(), "{status}: {stderr}");
    assert_eq!(stderr, "");
    h.stop_server().await;
}

#[tokio::test]
async fn a_crashing_client_leaves_the_servers_log_alone() {
    let h = Harness::new("cr3");
    let (status, stderr) = h.run_to_end_with(&["new", "-d"], &[CRASH]).await;
    assert_eq!(status.code(), Some(101), "{status}");
    assert!(stderr.contains(MESSAGE), "{stderr}");
    let log = h.server_log();
    assert!(!log.contains(MESSAGE), "{log}");
}
