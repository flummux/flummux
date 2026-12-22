//! A server that crashes says why in its log.

use std::process::Stdio;

use crate::harness::{Harness, NEW_DETACHED, closed_reader, full_pipe};

/// Makes tokio panic as the process builds its runtime, once its log is open.
const CRASH: (&str, &str) = ("TOKIO_WORKER_THREADS", "0");
/// Keeps the records of the server's start, but not the one of a panic.
const NO_PANICS: (&str, &str) = ("FLUMMUX_LOG", "info,flummux_server=off");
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

/// Crashes a server that cannot write to its log, with `env` in its
/// environment and `stderr` as its stderr, and checks that it still ends as a
/// crash does. Returns what it wrote to a piped `stderr`.
async fn crash_unable_to_log(socket: &str, env: &[(&str, &str)], stderr: Stdio) -> String {
    let h = Harness::new(socket);
    let (status, stderr) = h.run_unable_to_log(&["server"], env, stderr).await;
    assert_eq!(h.server_log(), "", "writes to the log fail");
    assert_eq!(status.code(), Some(101), "{status}");
    stderr
}

/// Like [`crash_unable_to_log`] with a stderr that works, and checks that it
/// got the server's ordinary records, and the panic's message once.
async fn crash_told_on_stderr(socket: &str, env: &[(&str, &str)]) -> String {
    let stderr = crash_unable_to_log(socket, env, Stdio::piped()).await;
    assert!(stderr.contains("INFO flummux: server starting"), "{stderr}");
    assert_eq!(stderr.matches(MESSAGE).count(), 1, "{stderr}");
    stderr
}

#[tokio::test]
async fn a_crash_that_nothing_can_record_still_ends_the_server() {
    crash_unable_to_log("cr4", &[CRASH], closed_reader()).await;
}

#[tokio::test]
async fn a_crash_the_log_cannot_take_is_recorded_on_stderr() {
    let stderr = crash_told_on_stderr("cr5", &[CRASH]).await;
    let (_, record) = stderr
        .split_once("ERROR flummux_server: thread 'main' panicked at ")
        .expect("the record is on stderr");
    assert!(record.contains("stack backtrace:\n"), "{stderr}");
}

#[tokio::test]
async fn a_crash_with_a_stderr_that_nobody_reads_still_ends_the_server() {
    let (_unread, stderr) = full_pipe();
    crash_unable_to_log("cr6", &[CRASH], stderr).await;
}

#[tokio::test]
async fn a_crash_the_filter_drops_is_still_told_on_stderr() {
    let stderr = crash_told_on_stderr("cr8", &[CRASH, NO_PANICS]).await;
    assert!(!stderr.contains("ERROR"), "the filter drops it: {stderr}");
}

#[tokio::test]
async fn a_crash_the_filter_drops_ends_a_server_whose_stderr_nobody_reads() {
    let (_unread, stderr) = full_pipe();
    crash_unable_to_log("cr9", &[CRASH, NO_PANICS], stderr).await;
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
