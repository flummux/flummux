//! Help on the command line, which the binary answers without a server.

use crate::harness::{Harness, READY_THEN_CAT};

/// Checks that nothing started a server.
fn assert_no_server(h: &Harness) {
    assert!(!h.socket_path().exists(), "no server was started");
}

#[tokio::test]
async fn help_needs_no_server_and_no_config() {
    let h = Harness::new("h1");
    h.write_default_config("not toml");
    let help = h.script_ok(&["help", "list-panes"]).await;
    assert!(help.starts_with("List the panes of a window\n"), "{help}");
    assert_eq!(h.script_ok(&["list-panes", "--help"]).await, help);
    assert_eq!(h.script_ok(&["lsp", "-h"]).await, help);

    let own = h.script_ok(&["help", "new"]).await;
    assert_eq!(h.script_ok(&["new-session", "--help"]).await, own);

    let (status, stderr) = h.run_in_pane_env(&["lsp", "--help"], Some("%0")).await;
    assert!(status.success() && stderr.is_empty(), "{status}: {stderr}");
    assert_no_server(&h);
}

#[tokio::test]
async fn help_for_an_unknown_command_fails_without_a_server() {
    let h = Harness::new("h2");
    for args in [["help", "nonsense"], ["nonsense", "--help"]] {
        let out = h.script(&args).await;
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert_eq!(out.stdout, b"", "{args:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(stderr, "flummux: unknown command: nonsense\n", "{args:?}");
    }
    assert_no_server(&h);
}

#[tokio::test]
async fn asking_a_running_server_for_help_runs_nothing() {
    let h = Harness::new("h3");
    h.new_detached_session("work", READY_THEN_CAT).await;
    let help = h.script_ok(&["kill-server", "--help"]).await;
    assert!(help.starts_with("Stop the server"), "{help}");

    assert_eq!(h.script_ok(&["split-window", "-h"]).await, "");
    let panes = h.script_ok(&["list-panes", "-F", "#{pane_id}"]).await;
    assert_eq!(panes, "%0\n%1\n");
    h.stop_server().await;
}

#[tokio::test]
async fn a_help_word_after_the_first_key_is_typed() {
    let h = Harness::new("h4");
    let script = r#"printf READY; read x; printf "GOT:%s" "$x"; exec cat"#;
    h.new_detached_session("work", script).await;
    let mut term = h.run(&["attach", "-t", "work"], &[]);
    term.read_until("READY").await;
    let typed = h.script_ok(&["send-keys", "a", "--help", "Enter"]).await;
    assert_eq!(typed, "");
    term.read_until("GOT:a--help").await;
    term.end_session().await;
    h.server_exits().await;
}

#[tokio::test]
async fn help_to_a_reader_that_has_gone_is_no_error() {
    let h = Harness::new("h5");
    let (status, stderr) = h.script_to_closed_reader(&["help", "list-panes"]).await;
    assert!(status.success() && stderr.is_empty(), "{status}: {stderr}");
}

#[tokio::test]
async fn the_top_level_help_is_the_same_however_it_is_asked_for() {
    let h = Harness::new("h6");
    h.write_default_config("not toml");
    let help = h.script_ok(&["--help"]).await;
    assert!(help.contains("list-panes"), "{help}");
    for word in ["-h", "help"] {
        assert_eq!(h.script_ok(&[word]).await, help, "{word}");
    }
    assert_no_server(&h);
}

#[tokio::test]
async fn help_on_a_terminal_is_plain() {
    let h = Harness::new("h7");
    let (out, status) = h.run_held(&["--help"]).release().await;
    assert!(status.success(), "{status}: {out}");
    assert!(out.contains("list-panes"), "{out}");
    assert!(!out.contains("\x1b["), "{out:?}");
}

#[tokio::test]
async fn the_version_is_one_line() {
    let h = Harness::new("h8");
    let version = concat!("flummux ", env!("CARGO_PKG_VERSION"), "\n");
    assert_eq!(h.script_ok(&["--version"]).await, version);
}

#[tokio::test]
async fn clap_texts_to_a_reader_that_has_gone_are_no_error() {
    let h = Harness::new("h9");
    for flag in ["--help", "--version"] {
        let (status, stderr) = h.script_to_closed_reader(&[flag]).await;
        assert!(status.success() && stderr.is_empty(), "{status}: {stderr}");
    }
}

#[tokio::test]
async fn a_usage_error_still_goes_to_stderr() {
    let h = Harness::new("h10");
    let out = h.script(&["new", "--nonsense"]).await;
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(out.stdout, b"");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("--nonsense"), "{stderr}");
}
