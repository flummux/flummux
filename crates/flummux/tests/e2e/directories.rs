//! The directories panes start in when the one they were to start in is gone,
//! and the directory a pane is in now.

use std::fs;
use std::path::Path;

use crate::harness::{Harness, Terminal};

#[tokio::test]
async fn a_session_whose_directory_was_deleted_still_opens_panes() {
    let h = Harness::new("gone");
    h.write_default_config("[options]\nremain-on-exit = \"on\"\n");
    let home = h.dir.path();
    let gone = home.canonicalize().expect("resolve the home").join("gone");
    fs::create_dir(&gone).expect("create the session's directory");
    let new = ["new", "-d", "-s", "work", "--", "/bin/sh", "-c", "exec cat"];
    assert_eq!(h.script_ok_in(&gone, &new).await, "");
    fs::remove_dir(&gone).expect("delete the session's directory");

    h.script_ok(&["split-window"]).await;
    h.script_ok(&["new-window"]).await;
    let panes = h
        .script_ok(&["list-panes", "-a", "-F", "#{pane_id} #{pane_dead}"])
        .await;
    assert_eq!(panes, "%0 0\n%1 0\n%2 0\n");

    h.script_ok(&["select-window", "-t", "0"]).await;
    let mut term = h.run_held(&["attach-session", "-t", "work"]);
    let at_home = r#"printf 'home:%s' "$PWD"; exec cat"#;
    h.script_ok(&["respawn-pane", "-k", "-t", "%0", at_home])
        .await;
    term.read_until(&format!("home:{}", home.display())).await;

    fs::create_dir(&gone).expect("make the session's directory again");
    let back = r#"printf '\n\nback:%s' "$PWD"; exec cat"#;
    h.script_ok(&["respawn-pane", "-k", "-t", "%0", back]).await;
    term.read_until(&format!("back:{}", gone.display())).await;

    end(&h, term).await;
}

#[tokio::test]
async fn a_kill_respawn_into_a_missing_directory_leaves_the_program_running() {
    let h = Harness::new("kept");
    h.new_detached_session("work", "exec cat").await;
    let mut term = h.run_held(&["attach-session", "-t", "work"]);
    let respawn = ["respawn-pane", "-k", "-c", "/nonexistent", "-t", "%0"];
    let (status, stderr) = h.run_to_end(&respawn).await;
    assert_eq!(status.code(), Some(1), "{stderr}");
    let why = "cannot use the directory \"/nonexistent\": No such file or directory";
    assert!(stderr.contains(why), "{stderr}");
    h.script_ok(&["send-keys", "still-here", "Enter"]).await;
    term.read_until("still-here").await;
    end(&h, term).await;
}

#[tokio::test]
async fn a_format_shows_the_directory_a_pane_is_in_now() {
    let h = Harness::new("cwd");
    h.write_default_config("");
    let script = "read _; cd bin; printf moved; exec cat";
    let new = ["new", "-d", "-s", "work", "--", "/bin/sh", "-c", script];
    assert_eq!(h.script_ok_in(Path::new("/usr"), &new).await, "");
    let list = ["list-panes", "-a", "-F", "#{pane_id} #{pane_current_path}"];
    assert_eq!(h.script_ok(&list).await, "%0 /usr\n");

    let mut term = h.run_held(&["attach-session", "-t", "work"]);
    h.script_ok(&["send-keys", "x", "Enter"]).await;
    term.read_until("moved").await;
    let display = ["display-message", "-p", "#{pane_current_path}"];
    assert_eq!(h.script_ok(&display).await, "/usr/bin\n");
    end(&h, term).await;
}

#[tokio::test]
async fn a_pane_and_a_window_open_where_another_pane_is() {
    let h = Harness::new("where");
    h.write_default_config("");
    fs::create_dir(h.dir.path().join(r"a b#c\d")).expect("create the pane's directory");
    let script = r"read _; cd 'a b#c\d'; printf moved; exec cat";
    let new = ["new", "-d", "-s", "work", "--", "/bin/sh", "-c", script];
    assert_eq!(h.script_ok_in(h.dir.path(), &new).await, "");
    let mut term = h.run_held(&["attach-session", "-t", "work"]);
    h.script_ok(&["send-keys", "x", "Enter"]).await;
    term.read_until("moved").await;

    let here = "#{pane_current_path}";
    let split = [
        "split-window",
        "-d",
        "-t",
        "%0",
        "-c",
        here,
        "/bin/cat",
        "-u",
    ];
    h.script_ok(&split).await;
    h.script_ok(&["new-window", "-c", here]).await;
    let format = "#{pane_id} #{pane_active} #{pane_current_path}";
    let panes = h.script_ok(&["list-panes", "-a", "-F", format]).await;
    let path = panes
        .lines()
        .next()
        .and_then(|row| row.strip_prefix("%0 1 "));
    let path = path.expect("%0 is listed first, as the active pane");
    assert!(path.ends_with(r"/a b#c\134d"), "{path}");
    assert_eq!(panes, format!("%0 1 {path}\n%1 0 {path}\n%2 1 {path}\n"));

    let missing = "cannot use the directory \"/nonexistent\": No such file or directory";
    for (line, why) in [
        (
            ["split-window", "-c", "src/#{pane_id}"],
            "not an absolute path",
        ),
        (["new-window", "-c", "/nonexistent"], missing),
    ] {
        let (status, stderr) = h.run_to_end(&line).await;
        assert_eq!(status.code(), Some(1), "{stderr}");
        assert!(stderr.contains(why), "{stderr}");
    }
    let left = h.script_ok(&["list-panes", "-a", "-F", "#{pane_id}"]).await;
    assert_eq!(left, "%0\n%1\n%2\n");
    end(&h, term).await;
}

/// Stops the server and checks that the client on `term` says so.
async fn end(h: &Harness, mut term: Terminal) {
    h.script_ok(&["kill-server"]).await;
    term.release_after("[server exited]").await;
    h.server_exits().await;
}
