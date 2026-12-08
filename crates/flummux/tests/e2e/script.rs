//! A script's view of the server: the read commands and `kill-server`, run
//! without a terminal and read from their stdout, stderr and exit status.

use std::borrow::Cow;
use std::process::Output;

use crate::harness::{Harness, READY_THEN_CAT, Terminal};

/// What a command wrote to stderr, for a failed assertion's message.
fn stderr(out: &Output) -> Cow<'_, str> {
    String::from_utf8_lossy(&out.stderr)
}

/// Creates the detached session `work`, whose pane runs `script`, and
/// attaches a held client to it that has shown `shown`: from then on the
/// server's screen holds it, so a capture cannot race it.
async fn work_showing(h: &Harness, script: &str, shown: &str) -> Terminal {
    h.new_detached_session("work", script).await;
    // attach-session -t, spelled in full.
    let mut term = h.run_held(&["attach-session", "-t", "work"]);
    term.read_until(shown).await;
    term
}

/// Stops the server from the command line and checks `term`, its one
/// attached client, held so its last words survive it exiting while
/// `kill-server` runs, says so and exits cleanly.
async fn kill_server(h: &Harness, mut term: Terminal) {
    h.script_ok(&["kill-server"]).await;
    term.release_after("[server exited]").await;
    h.server_exits().await;
}

#[tokio::test]
async fn a_script_lists_and_captures_what_it_created_then_stops_the_server() {
    let h = Harness::new("sc");
    let term = work_showing(&h, "printf 'hello\\n'; exec cat", "hello").await;

    assert_eq!(h.script_ok(&["has-session", "-t", "work"]).await, "");
    let missing = h.script(&["has-session", "-t", "nope"]).await;
    assert_eq!(missing.status.code(), Some(1), "{}", stderr(&missing));
    assert!(
        stderr(&missing).contains("can't find session: nope"),
        "{}",
        stderr(&missing)
    );

    let sessions = h
        .script_ok(&["list-sessions", "-F", "#{session_name} #{session_windows}"])
        .await;
    assert_eq!(sessions, "work 1\n");
    let panes = h
        .script_ok(&["list-panes", "-t", "work", "-F", "#{pane_id} #{pane_pid}"])
        .await;
    let pid = panes
        .strip_prefix("%0 ")
        .and_then(|rest| rest.trim_end().parse::<u32>().ok());
    assert!(pid.is_some_and(|pid| pid > 0), "{panes:?}");

    let capture = h.script_ok(&["capture-pane", "-p", "-t", "work"]).await;
    assert_eq!(capture.lines().next(), Some("hello"));
    let no_p = h.script(&["capture-pane", "-t", "work"]).await;
    assert_eq!(no_p.status.code(), Some(1), "{}", stderr(&no_p));
    assert!(
        stderr(&no_p).contains("flummux does not capture into a paste buffer"),
        "{}",
        stderr(&no_p)
    );

    kill_server(&h, term).await;
}

#[tokio::test]
async fn a_failed_read_writes_its_error_to_stderr_only() {
    let h = Harness::new("se");
    h.new_detached_session("work", READY_THEN_CAT).await;
    let failed = h.script(&["list-windows", "-t", "nope"]).await;
    assert_eq!(failed.status.code(), Some(1), "{}", stderr(&failed));
    assert!(failed.stdout.is_empty(), "{:?}", failed.stdout);
    assert_eq!(stderr(&failed), "flummux: can't find session: nope\n");

    h.script_ok(&["kill-server"]).await;
    h.server_exits().await;
}

#[tokio::test]
async fn a_reader_that_closes_early_is_not_an_error() {
    let h = Harness::new("sp");
    h.new_detached_session("work", READY_THEN_CAT).await;
    let (status, err) = h.script_to_closed_reader(&["list-sessions"]).await;
    assert!(status.success(), "{status}: {err}");
    assert_eq!(err, "");

    h.script_ok(&["kill-server"]).await;
    h.server_exits().await;
}

#[tokio::test]
async fn capture_with_escapes_keeps_the_colours_a_pane_printed() {
    let h = Harness::new("cc");
    let script = r"printf '\033[31mRED\033[0m plain\n'; exec cat";
    let term = work_showing(&h, script, "plain").await;

    let escaped = h
        .script_ok(&["capture-pane", "-p", "-e", "-t", "work"])
        .await;
    // Red is colour 1 of the 256-colour palette; the style resets before
    // `plain`, the default style.
    assert_eq!(
        escaped.lines().next(),
        Some("\x1b[0;38;5;1mRED\x1b[0m plain"),
        "{escaped:?}"
    );
    let plain = h.script_ok(&["capture-pane", "-p", "-t", "work"]).await;
    assert_eq!(plain.lines().next(), Some("RED plain"), "{plain:?}");

    kill_server(&h, term).await;
}
