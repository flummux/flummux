//! The configuration's warnings reach the person: on the command line and on
//! the screen of the client that starts the server.

use std::process::Output;

use crate::harness::{Harness, READY_THEN_CAT};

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
