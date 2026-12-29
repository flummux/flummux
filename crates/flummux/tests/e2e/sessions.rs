//! Sessions and windows changed from the command line: `-t` targets that
//! reach past the current session, renames, and kills seen by the clients
//! attached to what was killed and to what was not.

use crate::harness::{DETACH, Harness, NEW_DETACHED, READY_THEN_CAT, Terminal};

/// Detaches `term`, held ([`Harness::run_held`]) so its last words survive
/// it exiting, from `session`, then stops the server.
async fn detach_and_stop(h: &Harness, mut term: Terminal, session: &str) {
    term.write(DETACH).await;
    term.release_after(&format!("[detached (from session {session})]"))
        .await;
    h.stop_server().await;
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
    h.write_default_config("[options]\nautomatic-rename = false\n");
    h.new_detached_session("other", READY_THEN_CAT).await;
    // Both land in `other`, the session created last.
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

    h.stop_server().await;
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

/// What a picker runs in an ephemeral session: the pane's own program turns
/// the option on, which it can only do once the client is attached.
fn ephemeral() -> String {
    let flummux = env!("CARGO_BIN_EXE_flummux");
    format!("'{flummux}' set-option destroy-unattached on && printf READY; exec cat")
}

#[tokio::test]
async fn an_ephemeral_session_ends_with_its_terminal() {
    let h = Harness::new("du");
    let mut term = h.run(
        &["new", "-s", "scratch", "--", "/bin/sh", "-c", &ephemeral()],
        &[],
    );
    term.read_until("READY").await;
    term.hang_up().await;
    h.server_exits().await;
}

#[tokio::test]
async fn an_ephemeral_session_ends_beside_one_that_stays() {
    let h = Harness::new("dk");
    h.new_detached_session("kept", READY_THEN_CAT).await;
    let mut term = h.run_held(&["new", "-s", "scratch", "--", "/bin/sh", "-c", &ephemeral()]);
    term.read_until("READY").await;
    term.write(DETACH).await;
    term.release_after("[detached (from session scratch)]")
        .await;
    h.end_with_only_session("kept").await;
}

#[tokio::test]
async fn turning_it_on_for_a_detached_session_ends_it_at_once() {
    let h = Harness::new("dn");
    h.new_detached_session("kept", READY_THEN_CAT).await;
    h.new_detached_session("gone", READY_THEN_CAT).await;
    let set = h
        .script_ok(&["set-option", "-t", "gone", "destroy-unattached", "on"])
        .await;
    assert_eq!(set, "");
    h.end_with_only_session("kept").await;
}

#[tokio::test]
async fn the_status_bar_shows_the_session() {
    let h = Harness::new("sb");
    let mut term = h.run_held(&["new", "-s", "work"]);
    term.read_until("[work] 0:").await;
    detach_and_stop(&h, term, "work").await;
}

/// Makes `status_right` the `status-right` of the server `h` starts.
fn write_status_right(h: &Harness, status_right: &str) {
    h.write_default_config(&format!("[options]\nstatus-right = \"{status_right}\"\n"));
}

/// Starts a session on a server whose `status-right` is `status_right`,
/// with `env` added to the client's environment, and waits for `needle` on
/// the terminal.
async fn bar_shows(socket: &str, status_right: &str, env: &[(&str, &str)], needle: &str) {
    let h = Harness::new(socket);
    write_status_right(&h, status_right);
    let mut term = h.run_held_with(&["new"], env);
    term.read_until(needle).await;
    detach_and_stop(&h, term, "0").await;
}

#[tokio::test]
async fn a_status_command_runs_off_the_server() {
    bar_shows("sj", "#(echo from-a-job)", &[], "from-a-job").await;
}

#[tokio::test]
async fn a_status_command_runs_in_the_directory_the_session_was_created_in() {
    let h = Harness::new("sd");
    write_status_right(&h, "#(echo $(basename $(/bin/pwd)):$(basename $PWD).)");
    let mut term = h.run_held(&["new"]);
    let name = h.dir.path().file_name().unwrap().to_str().unwrap();
    term.read_until(&format!("{name}:{name}.")).await;
    detach_and_stop(&h, term, "0").await;
}

/// The variables of a pane of another server, and one of the user's own.
const IN_ANOTHER_PANE: &[(&str, &str)] = &[
    ("FLUMMUX", "/nowhere/flummux/old,1"),
    ("FLUMMUX_PANE", "%9"),
    ("KEPT", "kept"),
];
/// Shows the `$FLUMMUX_PANE` a status command sees, or `unset` when it has
/// none (an empty one shows as nothing), then its `$KEPT`.
const JOB_ENV: &str = "#(echo job=${FLUMMUX_PANE-unset},$KEPT.)";
/// What [`JOB_ENV`] shows on a server started [`IN_ANOTHER_PANE`].
const ONLY_THE_PANE_IS_GONE: &str = "job=unset,kept.";

#[tokio::test]
async fn a_status_command_has_no_pane_when_a_pane_started_the_server() {
    let h = Harness::new("sp1");
    write_status_right(&h, JOB_ENV);
    let (status, stderr) = h.run_to_end_with(NEW_DETACHED, IN_ANOTHER_PANE).await;
    assert!(status.success() && stderr.is_empty(), "{status}: {stderr}");
    let mut term = h.run_held(&["attach"]);
    term.read_until(ONLY_THE_PANE_IS_GONE).await;
    detach_and_stop(&h, term, "0").await;
}

#[tokio::test]
async fn only_panes_have_a_pane_id_on_a_server_run_by_hand_in_a_pane() {
    let h = Harness::new("sp2");
    write_status_right(&h, JOB_ENV);
    let _server = h.run(&["server"], IN_ANOTHER_PANE);
    h.server_logs("listening").await;
    let script = r#"printf "pane=%s." "$FLUMMUX_PANE"; exec cat"#;
    let mut term = h.run_held(&["new", "--", "/bin/sh", "-c", script]);
    term.read_until("pane=%0.").await;
    term.read_until(ONLY_THE_PANE_IS_GONE).await;
    detach_and_stop(&h, term, "0").await;
}

/// Regression for #232: any `$FLUMMUX`, even an empty one, refused these.
#[tokio::test]
async fn attaching_is_refused_only_in_a_pane_of_the_same_server() {
    let h = Harness::new("nest");
    let create = ["new", "-s", "work", "--", "/bin/sh", "-c", READY_THEN_CAT];
    let attach = ["attach", "-t", "work"];
    let elsewhere = "/nowhere/flummux/old,1";
    let cases: [(&[&str], &str); 4] = [
        (&create, elsewhere),
        (&attach, elsewhere),
        (&attach, "x"),
        (&attach, ""),
    ];
    for (args, server) in cases {
        let mut term = h.run_held_with(args, &[("FLUMMUX", server)]);
        term.read_until("READY").await;
        term.write(DETACH).await;
        term.release_after("[detached (from session work)]").await;
    }
    h.stop_server().await;
}

#[tokio::test]
async fn the_bar_shows_the_local_time_it_reads() {
    bar_shows("sc", "[%Z%z]", &[("TZ", "FLX-3")], "FLX+0300").await;
}

#[tokio::test]
async fn switch_client_in_a_pane_moves_the_client_watching_it() {
    let h = Harness::new("sw");
    h.new_detached_session("here", READY_THEN_CAT).await;
    h.new_detached_session("there", "printf ARRIVED; exec cat")
        .await;
    let mut term = h.run_held(&["attach-session", "-t", "here"]);
    term.read_until("READY").await;

    let (status, stderr) = h
        .run_in_pane_env(&["switch-client", "-t", "there"], Some("%0"))
        .await;
    assert!(status.success() && stderr.is_empty(), "{status}: {stderr}");
    term.read_until("ARRIVED").await;
    let attached = h
        .script_ok(&["list-sessions", "-F", "#{session_name} #{session_attached}"])
        .await;
    assert_eq!(attached, "here 0\nthere 1\n");
    h.script_ok(&["rename-session", "-t", "there", "moved"])
        .await;

    term.write(DETACH).await;
    term.release_after("[detached (from session moved)]").await;
    h.stop_server().await;
}

#[tokio::test]
async fn a_script_creates_an_unnamed_session_and_targets_it_by_id() {
    let h = Harness::new("pf");
    let run = ["--", "/bin/sh", "-c", READY_THEN_CAT];
    let first = h
        .script_ok(&[&["new", "-d", "-P"][..], &run[..]].concat())
        .await;
    assert_eq!(first, "0:\n");
    let by_id = ["new", "-d", "-P", "-F", "#{session_id}"];
    let id = h.script_ok(&[&by_id[..], &run[..]].concat()).await;
    assert_eq!(id, "$1\n");
    h.script_ok(&["has-session", "-t", id.trim_end()]).await;

    let bad = h.script(&["new", "-d", "-P", "-F", "#{nope}"]).await;
    assert_eq!(bad.status.code(), Some(1));
    assert!(bad.stdout.is_empty(), "{:?}", bad.stdout);
    let stderr = String::from_utf8_lossy(&bad.stderr);
    assert_eq!(stderr, "flummux: unknown format variable: nope\n");
    let names = h.script_ok(&["list-sessions", "-F", "#S"]).await;
    assert_eq!(names, "0\n1\n", "the bad format created nothing");

    h.stop_server().await;
}

#[tokio::test]
async fn launchers_that_race_for_one_session_all_get_it() {
    let h = Harness::new("ra");
    let format = "#{session_id} #{?pane_pid,started,starting}";
    let new = ["new", "-A", "-d", "-s", "work", "-P", "-F", format];
    let (a, b, c) = tokio::join!(h.script_ok(&new), h.script_ok(&new), h.script_ok(&new));
    let started = "$0 started\n";
    assert_eq!([a, b, c], [started; 3], "no server ran before");
    h.stop_server().await;
}

#[tokio::test]
async fn new_attach_creates_a_session_then_attaches_to_it() {
    let h = Harness::new("ac");
    // The line stays until a key, so a slow frame cannot miss it, and is
    // drawn whole, not around the blanks a box shares with the pane.
    h.write_default_config("[options.message]\ntype = \"line\"\ndisplay-time = 0\n");
    let format = "made #S #{?pane_pid,started,starting}";
    let new = [
        "new", "-A", "-s", "work", "-P", "-F", format, "--", "/bin/sh", "-c",
    ];
    let mut first = h.run_held(&[&new[..], &[READY_THEN_CAT][..]].concat());
    first.read_until("READY").await;
    first.read_until("made work started").await;
    let out = first.output();
    let at = |needle: &str| out.find(needle).expect("it was written");
    assert!(at("\x1b[?1049h") < at("made work started"), "{out:?}");

    let mut second = h.run_held(&["new", "-A", "-s", "work"]);
    second.read_until("READY").await;
    let sessions = h
        .script_ok(&["list-sessions", "-F", "#S #{session_attached}"])
        .await;
    assert_eq!(sessions, "work 2\n");
    second.write(DETACH).await;
    second.release_after("[detached (from session work)]").await;
    detach_and_stop(&h, first, "work").await;
}

/// Regression for #220: the sessions were made on the default server.
#[tokio::test]
async fn new_detached_in_a_pane_uses_the_panes_server() {
    let h = Harness::new("np");
    h.new_detached_session("first", READY_THEN_CAT).await;

    let taken = ["new", "-d", "-s", "first", "--", "true"];
    let (status, stderr) = h.run_in_pane_env(&taken, Some("%0")).await;
    assert_eq!(status.code(), Some(1), "{stderr}");
    assert_eq!(stderr, "flummux: duplicate session: first\n");

    let run = ["-s", "second", "--", "/bin/sh", "-c", READY_THEN_CAT];
    // The server runs, so the file is not read.
    let create = [&["-f", "/nonexistent.toml", "new", "-d"][..], &run[..]].concat();
    let find = [&["new", "-A", "-d"][..], &run[..]].concat();
    for (new, pane) in [(create, "%0"), (find, "not-a-pane")] {
        let (status, stderr) = h.run_in_pane_env(&new, Some(pane)).await;
        assert!(status.success() && stderr.is_empty(), "{new:?}: {stderr}");
    }
    let names = h.script_ok(&["list-sessions", "-F", "#S"]).await;
    assert_eq!(names, "first\nsecond\n");
    h.stop_server().await;
}

/// Regression for #145: the pane got `^H`, which erases nothing there.
#[tokio::test]
async fn backspace_erases_on_a_terminal_whose_erase_character_is_control_h() {
    let h = Harness::new("bs");
    // `cat -v` shows a `^H` the pane's line editing did not take, which `cat`
    // would print as a move left that also ends up looking like `ac`.
    let script = "printf READY; exec cat -v";
    let mut term = h.run_held_erasing("^H", &["new", "-s", "bs", "--", "/bin/sh", "-c", script]);
    term.read_until("READY").await;
    term.write(b"ab\x08c\r").await;
    term.read_until_screen(|rows| rows.iter().any(|row| row == "ac"))
        .await;
    detach_and_stop(&h, term, "bs").await;
}
