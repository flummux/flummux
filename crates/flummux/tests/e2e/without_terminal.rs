//! Attaching needs a terminal: with stdin or stdout redirected it is refused
//! before a server is reached, and what does not attach works as ever.

use crate::harness::{HELD, Harness, READY_THEN_CAT};

const REFUSED: &str = "flummux: open terminal failed: not a terminal\r\n";
/// Every way to ask for an attachment.
const ATTACHING: [&[&str]; 4] = [&[], &["new"], &["new", "-A", "-s", "work"], &["attach"]];

/// Runs `flummux <args>` with `redirect` applied, on a terminal, and checks
/// the refusal is all it wrote there.
async fn refused(h: &Harness, redirect: &str, args: &[&str]) {
    std::fs::write(h.dir.path().join("typed"), "echo PIPED\n").expect("write the input");
    let (out, status) = h.run_held_redirected(redirect, args).release().await;
    assert_eq!(out, format!("{REFUSED}{HELD}"), "{args:?} {redirect}");
    assert_eq!(status.code(), Some(1), "{args:?} {redirect}");
}

/// Checks that every way to attach is refused with `redirect` applied before
/// it makes the runtime directory, which holds the socket and the log.
async fn all_refused(h: &Harness, redirect: &str) {
    for args in ATTACHING {
        refused(h, redirect, args).await;
        let runtime_dir = h.dir.path().join("flummux");
        assert!(!runtime_dir.exists(), "{args:?} set something up");
    }
}

/// Regression for #253: the file was typed into the pane's shell.
#[tokio::test]
async fn redirected_input_is_refused_before_a_server_starts() {
    all_refused(&Harness::new("nt1"), "<typed").await;
}

#[tokio::test]
async fn redirected_output_is_refused_before_anything_is_drawn() {
    let h = Harness::new("nt2");
    all_refused(&h, ">>drawn").await;
    let drawn = std::fs::read(h.dir.path().join("drawn")).expect("read the output");
    assert_eq!(drawn, b"");
}

#[tokio::test]
async fn a_refused_attach_leaves_a_running_session_alone() {
    let h = Harness::new("nt3");
    h.new_detached_session("work", READY_THEN_CAT).await;
    refused(&h, "<typed", &["attach", "-t", "work"]).await;
    refused(&h, "<typed", &["new", "-A", "-s", "work"]).await;
    let listing = ["list-sessions", "-F", "#{session_name} #{session_attached}"];
    assert_eq!(h.script_ok(&listing).await, "work 0\n");
    h.end_with_only_session("work").await;
}

/// As in tmux: advice on nesting would not help here.
#[tokio::test]
async fn redirected_input_inside_a_pane_is_not_called_nesting() {
    let h = Harness::new("nt4");
    let (status, stderr) = h.run_in_pane_env(&["attach"], Some("%0")).await;
    assert_eq!(status.code(), Some(1), "{stderr}");
    assert_eq!(stderr, "flummux: open terminal failed: not a terminal\n");
}

#[tokio::test]
async fn a_detached_create_takes_redirected_input() {
    let h = Harness::new("nt5");
    std::fs::write(h.dir.path().join("typed"), "echo PIPED\n").expect("write the input");
    let new = [
        "new",
        "-d",
        "-s",
        "work",
        "--",
        "/bin/sh",
        "-c",
        READY_THEN_CAT,
    ];
    let (out, status) = h.run_held_redirected("<typed", &new).release().await;
    assert_eq!(out, HELD);
    assert!(status.success(), "{status}");
    h.end_with_only_session("work").await;
}
