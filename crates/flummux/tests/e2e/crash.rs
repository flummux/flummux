//! A server that crashes says why in its log.

use crate::harness::Harness;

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

#[tokio::test]
async fn a_crash_that_nothing_can_record_still_ends_the_server() {
    let h = Harness::new("cr4");
    let status = h.run_unable_to_write(&["server"], &[CRASH]).await;
    assert_eq!(h.server_log(), "", "writes to the log fail");
    assert_eq!(status.code(), Some(101), "{status}");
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
