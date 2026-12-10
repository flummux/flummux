//! Sessions and windows changed from the command line: `-t` targets that
//! reach past the current session, renames, and kills seen by the clients
//! attached to what was killed and to what was not.

use crate::harness::{DETACH, Harness, READY_THEN_CAT, Terminal};

/// Detaches `term`, held ([`Harness::run_held`]) so its last words survive
/// it exiting, from `session`, then stops the server.
async fn detach_and_stop(h: &Harness, mut term: Terminal, session: &str) {
    term.write(DETACH).await;
    term.release_after(&format!("[detached (from session {session})]"))
        .await;
    h.script_ok(&["kill-server"]).await;
    h.server_exits().await;
}

/// Lists the windows of `session` by index and name.
async fn windows_of(h: &Harness, session: &str) -> String {
    let format = "#{window_index} #{window_name}";
    h.script_ok(&["list-windows", "-t", session, "-F", format])
        .await
}

#[tokio::test]
async fn targets_reach_a_window_of_another_session() {
    let h = Harness::new("tg");
    h.new_detached_session("other", READY_THEN_CAT).await;
    // Both land in `other`, the most recently used session.
    h.script_ok(&["new-window"]).await;
    h.script_ok(&["new-window"]).await;
    h.new_detached_session("here", READY_THEN_CAT).await;

    h.script_ok(&["kill-window", "-t", "other:1"]).await;
    h.script_ok(&["rename-window", "-t", "other:2", "renamed"])
        .await;
    assert_eq!(windows_of(&h, "other").await, "0 sh\n2 renamed\n");
    let current = h
        .script_ok(&["list-windows", "-F", "#{session_name} #{window_index}"])
        .await;
    assert_eq!(current, "here 0\n", "the current session is untouched");

    h.script_ok(&["kill-server"]).await;
    h.server_exits().await;
}

#[tokio::test]
async fn a_renamed_session_answers_to_its_new_name_only() {
    let h = Harness::new("rn");
    h.new_detached_session("old", READY_THEN_CAT).await;
    h.script_ok(&["rename-session", "-t", "old", "new"]).await;

    let old = h.script(&["has-session", "-t", "old"]).await;
    let stderr = String::from_utf8_lossy(&old.stderr);
    assert_eq!(old.status.code(), Some(1), "{stderr}");
    assert!(old.stdout.is_empty(), "{:?}", old.stdout);
    assert_eq!(stderr, "flummux: can't find session: old\n");
    assert_eq!(h.script_ok(&["has-session", "-t", "new"]).await, "");

    let mut term = h.run_held(&["attach-session", "-t", "new"]);
    term.read_until("READY").await;
    detach_and_stop(&h, term, "new").await;
}

#[tokio::test]
async fn kill_session_ends_only_the_killed_sessions_client() {
    let h = Harness::new("kx");
    let new = |name| ["new", "-s", name, "--", "/bin/sh", "-c", READY_THEN_CAT];
    // Held, so its last words survive it exiting while kill-session runs.
    let mut doomed = h.run_held(&new("doomed"));
    doomed.read_until("READY").await;
    let mut kept = h.run(&new("kept"), &[]);
    kept.read_until("READY").await;

    h.script_ok(&["kill-session", "-t", "doomed"]).await;
    doomed.release_after("[exited]").await;

    let sessions = h
        .script_ok(&["list-sessions", "-F", "#{session_name} #{session_attached}"])
        .await;
    assert_eq!(sessions, "kept 1\n");
    kept.write(b"alive\r").await;
    kept.read_until("alive").await;
    kept.end_session().await;
    h.server_exits().await;
}

#[tokio::test]
async fn the_status_bar_shows_the_session() {
    let h = Harness::new("sb");
    let mut term = h.run_held(&["new", "-s", "work"]);
    term.read_until("[work] 0:").await;
    detach_and_stop(&h, term, "work").await;
}

/// Starts a session on a server whose `status-right` is `status_right`,
/// with `env` added to the client's environment, and waits for `needle` on
/// the terminal.
async fn bar_shows(socket: &str, status_right: &str, env: &[(&str, &str)], needle: &str) {
    let h = Harness::new(socket);
    h.write_default_config(&format!("[options]\nstatus-right = \"{status_right}\"\n"));
    let mut term = h.run_held_with(&["new"], env);
    term.read_until(needle).await;
    detach_and_stop(&h, term, "0").await;
}

#[tokio::test]
async fn a_status_command_runs_off_the_server() {
    bar_shows("sj", "#(echo from-a-job)", &[], "from-a-job").await;
}

#[tokio::test]
async fn the_bar_shows_the_local_time_it_reads() {
    bar_shows("sc", "[%Z%z]", &[("TZ", "FLX-3")], "FLX+0300").await;
}
