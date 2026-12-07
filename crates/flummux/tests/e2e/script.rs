//! A script's view of the server: the read commands and `kill-server`, run
//! without a terminal and read from their stdout, stderr and exit status.

use std::borrow::Cow;
use std::process::Output;

use crate::harness::Harness;

/// What a command wrote to stderr, for a failed assertion's message.
fn stderr(out: &Output) -> Cow<'_, str> {
    String::from_utf8_lossy(&out.stderr)
}

#[tokio::test]
async fn a_script_lists_and_captures_what_it_created_then_stops_the_server() {
    let h = Harness::new("sc");
    let script = "printf 'hello\\n'; exec cat";
    let (status, err) = h
        .run_to_end(&[
            "new-session",
            "-d",
            "-s",
            "work",
            "--",
            "/bin/sh",
            "-c",
            script,
        ])
        .await;
    assert!(status.success(), "{err}");
    // attach-session -t, spelled in full; once the client shows "hello" the
    // server's screen holds it, so the capture below cannot race it.
    let mut term = h.run(&["attach-session", "-t", "work"], &[]);
    term.read_until("hello").await;

    let has = h.script(&["has-session", "-t", "work"]).await;
    assert!(
        has.status.success() && has.stdout.is_empty(),
        "{}",
        stderr(&has)
    );
    let missing = h.script(&["has-session", "-t", "nope"]).await;
    assert_eq!(missing.status.code(), Some(1), "{}", stderr(&missing));
    assert!(
        stderr(&missing).contains("can't find session: nope"),
        "{}",
        stderr(&missing)
    );

    let sessions = h
        .script(&["list-sessions", "-F", "#{session_name} #{session_windows}"])
        .await;
    assert_eq!(
        String::from_utf8_lossy(&sessions.stdout),
        "work 1\n",
        "{}",
        stderr(&sessions)
    );
    let panes = h
        .script(&["list-panes", "-t", "work", "-F", "#{pane_id} #{pane_pid}"])
        .await;
    let listed = String::from_utf8_lossy(&panes.stdout);
    let pid = listed
        .strip_prefix("%0 ")
        .and_then(|rest| rest.trim_end().parse::<u32>().ok());
    assert!(
        pid.is_some_and(|pid| pid > 0),
        "{listed:?}: {}",
        stderr(&panes)
    );

    let capture = h.script(&["capture-pane", "-p", "-t", "work"]).await;
    assert_eq!(
        String::from_utf8_lossy(&capture.stdout).lines().next(),
        Some("hello"),
        "{}",
        stderr(&capture)
    );
    let no_p = h.script(&["capture-pane", "-t", "work"]).await;
    assert_eq!(no_p.status.code(), Some(1), "{}", stderr(&no_p));
    assert!(
        stderr(&no_p).contains("flummux has no paste buffers"),
        "{}",
        stderr(&no_p)
    );

    let killed = h.script(&["kill-server"]).await;
    assert!(killed.status.success(), "{}", stderr(&killed));
    term.read_until("[server exited]").await;
    assert!(term.finish().await.success());
    h.server_exits().await;
}
