//! The configuration's warnings, and how a reload went, reach the person: on
//! the command line and on the screen of the client that starts the server.

use std::process::Output;

use crate::harness::{DETACH, Harness, NEW_DETACHED, READY_THEN_CAT};

/// Runs `source-file` from the command line on a server that started
/// quietly, with `config` as the file it reads.
async fn reload_from_the_command_line(name: &str, config: &str) -> Output {
    let h = Harness::new(name);
    h.new_detached_session("work", READY_THEN_CAT).await;
    let file = h.dir.path().join("grant.toml");
    std::fs::write(&file, config).expect("write the config");
    h.script(&["source-file", file.to_str().expect("a utf-8 path")])
        .await
}

#[tokio::test]
async fn source_file_on_the_command_line_prints_the_warning() {
    let out = reload_from_the_command_line("aw1", "[agents]\nallow = [\"pane.focus\"]\n").await;
    assert!(out.status.success(), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "flummux: warning: agents may run dangerous actions: pane.focus (set warning = false in [agents] to hide this)\n"
    );
}

#[tokio::test]
async fn warning_false_keeps_source_file_on_the_command_line_quiet() {
    let config = "[agents]\nallow = [\"pane.focus\"]\nwarning = false\n";
    let out = reload_from_the_command_line("aw2", config).await;
    assert!(
        out.status.success() && out.stdout.is_empty() && out.stderr.is_empty(),
        "{out:?}"
    );
}

/// What the client drew once it took over the terminal: everything after it
/// entered the alternate screen, so the warning the pre-start check printed
/// on stderr does not count.
fn drawn(out: &str) -> &str {
    const ENTER_ALTERNATE_SCREEN: &str = "\x1b[?1049h";
    out.split_once(ENTER_ALTERNATE_SCREEN)
        .unwrap_or_else(|| panic!("the client never entered the alternate screen: {out:?}"))
        .1
}

#[tokio::test]
async fn the_client_that_starts_the_server_shows_the_warning() {
    let h = Harness::new("aw3");
    h.write_default_config("[agents]\nallow = [\"pane.focus\"]\n");
    let mut term = h.run_held(&["new", "--", "/bin/sh", "-c", READY_THEN_CAT]);
    term.read_until("any key closes").await;
    let out = term.output();
    assert!(drawn(&out).contains("pane.focus"), "{out:?}");
    term.write(b"q").await;
    term.write(DETACH).await;
    term.release_after("[detached").await;
}

#[tokio::test]
async fn a_config_file_created_after_the_start_is_read_on_reload() {
    let h = Harness::new("aw4");
    h.new_detached_session("work", READY_THEN_CAT).await;
    h.write_default_config("[agents]\nallow = [\"pane.focus\"]\n");
    let out = h.script(&["source-file"]).await;
    assert!(out.status.success(), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("agents may run dangerous actions: pane.focus"),
        "{stderr}"
    );
}

#[tokio::test]
async fn a_reload_that_finds_no_config_file_says_so() {
    let h = Harness::new("aw5");
    h.write_default_config("[agents]\nallow = [\"pane.focus\"]\nwarning = false\n");
    h.new_detached_session("work", READY_THEN_CAT).await;
    let file = h.default_config_path();
    std::fs::remove_file(&file).expect("remove the config");
    let out = h.script(&["source-file"]).await;
    assert!(out.status.success() && out.stdout.is_empty(), "{out:?}");
    let looked_for = [
        &file,
        &file.with_file_name("flummux.toml"),
        &h.dir.path().join(".flummux.toml"),
    ]
    .map(|file| file.display().to_string());
    let missing = format!("{} not found: using the defaults", looked_for.join(", "));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        format!("flummux: warning: {missing}\n")
    );
    h.server_logs(&missing).await;
    let log = h.server_log();
    let line = log
        .lines()
        .find(|line| line.contains(&missing))
        .expect("the line waited for");
    assert!(line.contains(" WARN "), "{line}");
}

#[tokio::test]
async fn a_reload_whose_named_file_is_gone_fails() {
    let h = Harness::new("aw6");
    let file = h.dir.path().join("named.toml");
    std::fs::write(&file, "").expect("write the config");
    let path = file.to_str().expect("a utf-8 path");
    h.script_ok(&[&["-f", path], NEW_DETACHED].concat()).await;
    std::fs::remove_file(&file).expect("remove the config");
    let out = h.script(&["source-file"]).await;
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.starts_with(&format!("flummux: {path}: cannot read: ")),
        "{stderr}"
    );
    assert!(!stderr.contains("using the defaults"), "{stderr}");
}
