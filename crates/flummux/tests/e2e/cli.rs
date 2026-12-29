//! The terminal client and the command line, end to end: sessions, attaching
//! and detaching, commands run from inside a pane, and the config check
//! before a server starts.

use rustix::process::{Signal, kill_process};

use crate::harness::{DETACH, HELD, Harness, NEW_DETACHED, READY_THEN_CAT};

#[tokio::test]
async fn new_detach_attach_round_trip() {
    let h = Harness::new("t");
    let mut first = h.run(
        &["new", "-s", "work", "--", "/bin/sh", "-c", READY_THEN_CAT],
        &[],
    );
    first.read_until("READY").await;
    first.write(b"abc\r").await;
    first.read_until("abc").await;
    first.write(DETACH).await;
    first.read_until("[detached (from session work)]").await;
    assert!(first.finish().await.success());

    let mut second = h.run(&["attach", "-t", "work"], &[]);
    second.read_until("READY").await;
    second.read_until("abc").await;
    second.end_session().await;
    h.server_exits().await;
}

#[tokio::test]
async fn a_signalled_client_restores_the_terminal_and_keeps_the_session() {
    let h = Harness::new("s1");
    // The shell keeps the terminal open, so what the client writes as it
    // exits is still there to read.
    let mut term = h.run_held_beside(&["new", "-s", "work", "--", "/bin/sh", "-c", READY_THEN_CAT]);
    let client = term.beside_pid().await;
    term.read_until("READY").await;
    kill_process(client, Signal::TERM).expect("signal the client");
    let (out, status) = term.release().await;
    assert_eq!(status.code(), Some(1), "{out:?}");
    let left = out.rfind("\x1b[?1049l").expect("left the alternate screen");
    assert!(
        left > out.rfind("\x1b[?1049h").expect("entered it"),
        "{out:?}"
    );
    assert!(
        left < out.rfind("[terminated]").expect("exit line"),
        "{out:?}"
    );

    // Closing the PTY master is a real hang-up: the kernel sends SIGHUP.
    let mut t = h.run(&["attach", "-t", "work"], &[]);
    t.read_until("READY").await;
    let status = t.hang_up().await;
    assert_eq!(status.code(), Some(1), "{status:?}");

    let mut again = h.run(&["attach", "-t", "work"], &[]);
    again.read_until("READY").await;
    again.end_session().await;
    h.server_exits().await;
}

/// Runs `flummux <args>` on a terminal and checks it prints `why`, exits
/// with status 1 and leaves no server behind.
async fn fails_on_a_terminal(h: &Harness, args: &[&str], why: &str) {
    let (out, status) = h.run_held(args).release().await;
    assert!(out.contains(why), "{out:?}");
    assert_eq!(status.code(), Some(1), "{out:?}");
    h.server_exits().await;
}

#[tokio::test]
async fn attach_with_no_server_reports_no_sessions() {
    let h = Harness::new("t2");
    fails_on_a_terminal(&h, &["attach"], "no sessions").await;
}

#[tokio::test]
async fn detached_new_session_then_attach() {
    let h = Harness::new("t3");
    let mut create = h.run(
        &[
            "new",
            "-d",
            "-s",
            "bg",
            "--",
            "/bin/sh",
            "-c",
            "printf BG; exec cat",
        ],
        &[],
    );
    assert!(create.finish().await.success());
    assert_eq!(create.output(), "", "a detached create prints nothing");

    let mut attached = h.run(&["attach", "-t", "bg"], &[]);
    attached.read_until("BG").await;
    attached.end_session().await;
    h.server_exits().await;
}

#[tokio::test]
async fn new_detached_whose_command_cannot_start_fails_with_why() {
    let h = Harness::new("e1");
    let (status, out) = h
        .run_to_end(&["new", "-d", "--", "/nonexistent/flummux-e2e"])
        .await;
    assert_eq!(status.code(), Some(1), "{out}");
    assert!(
        out.contains("%0 did not start: cannot start the pane's process"),
        "{out}"
    );
    h.server_exits().await;
}

#[tokio::test]
async fn new_whose_command_cannot_start_exits_with_why() {
    let h = Harness::new("e2");
    let args = ["new", "--", "/nonexistent/flummux-e2e"];
    let why = "[exited: %0 did not start: cannot start the pane's process";
    fails_on_a_terminal(&h, &args, why).await;
}

const NESTED: &str = "flummux: sessions should be nested with care, unset $FLUMMUX to force";

#[tokio::test]
async fn attaching_to_the_panes_own_server_is_refused_and_starts_none() {
    let h = Harness::new("t4");
    let own = format!("{},1", h.socket_path().display());
    let attaching: [&[&str]; 3] = [&[], &["new", "-A", "-s", "work"], &["attach"]];
    for args in attaching {
        let mut term = h.run_held_with(args, &[("FLUMMUX", own.as_str())]);
        let (out, status) = term.release().await;
        assert_eq!(out, format!("{NESTED}\r\n{HELD}"), "{args:?}");
        assert_eq!(status.code(), Some(1), "{args:?}");
        let runtime_dir = h.dir.path().join("flummux");
        assert!(!runtime_dir.exists(), "{args:?} set something up");
    }
}

#[tokio::test]
async fn attaching_in_a_real_pane_is_refused_with_and_without_dash_l() {
    const FLUMMUX: &str = env!("CARGO_BIN_EXE_flummux");
    let h = Harness::new("t4p");
    let script = format!("{FLUMMUX} attach; {FLUMMUX} new; {FLUMMUX} -L t4p attach; exec cat");
    h.new_detached_session("work", &script).await;
    let mut term = h.run_held(&["attach", "-t", "work"]);
    term.read_until_screen(|rows| rows.iter().filter(|row| *row == NESTED).count() == 3)
        .await;
    h.stop_server_under(term).await;
}

/// Runs `flummux <args>` as a program in pane `pane` would, and checks it
/// succeeded.
async fn run_in_pane(h: &Harness, pane: Option<&str>, args: &[&str]) {
    let (status, stderr) = h.run_in_pane_env(args, pane).await;
    assert!(status.success(), "{args:?} failed: {stderr}");
}

#[tokio::test]
async fn flummux_select_pane_from_inside_a_pane() {
    let h = Harness::new("t5");
    let script = r#"printf READY; read x; printf "GOT:%s" "$x"; exec cat"#;
    h.new_detached_session("cli", script).await;
    let mut term = h.run(&["attach", "-t", "cli"], &[]);
    term.read_until("READY").await;

    run_in_pane(&h, Some("%0"), &["split-window", "-h"]).await;
    run_in_pane(&h, Some("%1"), &["select-pane", "-L"]).await;
    run_in_pane(&h, None, &["send-keys", "zz", "Enter"]).await;
    term.read_until("GOT:zz").await;
    term.write(DETACH).await;
    term.read_until("[detached").await;
    assert!(term.finish().await.success());
}

#[tokio::test]
async fn cli_without_server_errors() {
    let h = Harness::new("t6");
    let expected = format!(
        "flummux: no server running on {}\n",
        h.socket_path().display()
    );
    let commands: [&[&str]; 3] = [
        &["select-pane", "-L"],
        &["new", "-d", "--", "true"],
        &["new", "-A", "-d", "--", "true"],
    ];
    for args in commands {
        let (status, stderr) = h.run_in_pane_env(args, Some("%0")).await;
        assert_eq!(status.code(), Some(1), "{args:?}: {stderr}");
        assert_eq!(stderr, expected, "{args:?}");
        let runtime_dir = h.dir.path().join("flummux");
        assert!(!runtime_dir.exists(), "{args:?} set something up");
    }
}

#[tokio::test]
async fn a_server_command_starts_no_server() {
    let h = Harness::new("t6n");
    let (status, stderr) = h.run_to_end(&["list-sessions"]).await;
    assert_eq!(status.code(), Some(1), "{stderr}");
    let socket = h.socket_path();
    let expected = format!("flummux: no server running on {}\n", socket.display());
    assert_eq!(stderr, expected);
    let runtime_dir = h.dir.path().join("flummux");
    assert!(!runtime_dir.exists(), "something was set up");
}

#[tokio::test]
async fn server_does_not_stay_in_the_starting_directory() {
    let h = Harness::new("t5");
    // The client starts in the harness directory, so a server that kept it
    // would log that path.
    h.new_detached_session("bg", READY_THEN_CAT).await;
    let log = h.server_log();
    assert!(log.lines().any(|l| l.ends_with("cwd=/")), "{log}");

    let mut attached = h.run(&["attach", "-t", "bg"], &[]);
    // The pane's output means the client is attached and in raw mode. Input
    // typed earlier would be consumed by the terminal's own line discipline,
    // which Linux does not hide the way macOS's timing happens to.
    attached.read_until("READY").await;
    attached.end_session().await;
    h.server_exits().await;
}

#[tokio::test]
async fn bad_config_is_reported_before_start() {
    let h = Harness::new("c1");
    h.write_default_config("[options]\nprefx = 1\n");
    let (status, out) = h.run_to_end(NEW_DETACHED).await;
    assert_eq!(status.code(), Some(1), "{out}");
    assert!(out.contains("config.toml"), "{out}");
    assert!(out.contains("prefx"), "{out}");
    assert!(!h.socket_path().exists(), "no server was started");
}

#[tokio::test]
async fn a_setting_that_cannot_be_used_is_reported_once() {
    let h = Harness::new("c8");
    h.write_default_config("[actions.split-window]\nhorizontal = \"Ctl-a\"\n");
    let (status, out) = h.run_to_end(NEW_DETACHED).await;
    assert_eq!(status.code(), Some(1), "{out}");
    let line = format!(
        "flummux: {}: [actions.split-window] horizontal: unknown key \"Ctl-a\"\n",
        h.default_config_path().display()
    );
    assert_eq!(out, line);
    assert!(!h.socket_path().exists(), "no server was started");
}

#[tokio::test]
async fn a_toml_syntax_error_is_reported_once() {
    let h = Harness::new("c9");
    h.write_default_config("[options\n");
    let (status, out) = h.run_to_end(NEW_DETACHED).await;
    assert_eq!(status.code(), Some(1), "{out}");
    assert_eq!(out.matches("1 | [options").count(), 1, "{out}");
}

#[tokio::test]
async fn explicit_missing_file_is_an_error() {
    let h = Harness::new("c2");
    let (status, out) = h
        .run_to_end(&["-f", "/nonexistent.toml", "new", "-d"])
        .await;
    assert_eq!(status.code(), Some(1), "{out}");
    assert_eq!(
        out,
        "flummux: /nonexistent.toml: cannot read: No such file or directory (os error 2)\n"
    );
    assert!(!h.socket_path().exists(), "no server was started");
}

#[tokio::test]
async fn relative_f_is_resolved_against_client_cwd() {
    let h = Harness::new("c3");
    std::fs::write(
        h.dir.path().join("cfg.toml"),
        "[options]\ndefault-command = \"printf ok; sleep 30\"\n",
    )
    .expect("write the config");
    let mut term = h.run(&["-f", "cfg.toml", "new"], &[]);
    term.read_until("ok").await;
    term.write(DETACH).await;
    assert!(term.finish().await.success());
}

#[tokio::test]
async fn dangerous_allow_warns_but_starts() {
    let h = Harness::new("c5");
    h.write_default_config("[agents]\nallow = [\"pane.focus\"]\n");
    let (status, out) = h.run_to_end(NEW_DETACHED).await;
    assert!(status.success(), "{out}");
    assert!(
        out.contains("agents may run dangerous actions: pane.focus"),
        "{out}"
    );
    assert!(out.contains("warning = false"), "{out}");
    assert!(out.contains("flummux: warning: "), "{out}");
}

/// Starts a server with `config` as the default config and checks that the
/// pre-start check prints nothing.
async fn starts_silently(name: &str, config: &str) {
    let h = Harness::new(name);
    h.write_default_config(config);
    let (status, out) = h.run_to_end(NEW_DETACHED).await;
    assert!(status.success(), "{out}");
    assert_eq!(out, "");
}

#[tokio::test]
async fn warning_false_silences_the_warning() {
    starts_silently(
        "c6",
        "[agents]\nallow = [\"pane.focus\"]\nwarning = false\n",
    )
    .await;
}

#[tokio::test]
async fn tmux_parity_fixture_loads_without_warnings() {
    starts_silently("c7", include_str!("../fixtures/tmux-parity.toml")).await;
}

#[tokio::test]
async fn a_script_arranges_and_swaps_panes() {
    let h = Harness::new("arrange");
    h.new_detached_session("work", READY_THEN_CAT).await;
    for pane in ["%0", "%1"] {
        run_in_pane(&h, Some(pane), &["split-window", "-h"]).await;
    }
    let arranged = h
        .script_ok(&["select-layout", "-t", "%0", "even-vertical"])
        .await;
    assert_eq!(arranged, "");
    let swapped = h.script_ok(&["swap-pane", "-s", "%0", "-t", "%2"]).await;
    assert_eq!(swapped, "");
    let listing = [
        "list-panes",
        "-t",
        "work",
        "-F",
        "#{pane_id} #{pane_active}",
    ];
    assert_eq!(h.script_ok(&listing).await, "%2 1\n%1 0\n%0 0\n");

    let refused = h.script(&["select-layout", "bogus"]).await;
    assert_eq!(refused.status.code(), Some(1));
    assert_eq!(refused.stdout, b"");
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(
        stderr.contains("invalid argument \"bogus\" for select-layout"),
        "{stderr}"
    );
}

#[tokio::test]
async fn a_dead_pane_shows_why_and_respawns() {
    let h = Harness::new("rp");
    h.write_default_config("[options]\nremain-on-exit = \"on\"\n");
    h.new_detached_session("work", "printf 'bye\\n'; read _; exit 3")
        .await;
    let mut term = h.run_held(&["attach-session", "-t", "work"]);
    term.read_until("bye").await;
    term.write(b"\r").await;
    term.read_until_screen(|rows| rows[22] == "Pane is dead (status 3)")
        .await;
    let respawn = ["respawn-pane", "-t", "work", "printf 'again\\n'; exec cat"];
    assert_eq!(h.script_ok(&respawn).await, "");
    term.read_until("again").await;
    let (status, stderr) = h.run_to_end(&["kill-server"]).await;
    assert!(status.success(), "{stderr}");
    term.release_after("[server exited]").await;
    h.server_exits().await;
}
