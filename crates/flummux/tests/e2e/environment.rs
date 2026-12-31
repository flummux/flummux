//! Which environment is used where: the formats of the config read the
//! server's, and no other format does; new panes get the variables that their
//! session took from a client.

use crate::harness::{Harness, READY_THEN_CAT, Terminal};

#[tokio::test]
async fn only_the_configs_formats_read_the_servers_environment() {
    const WARNING: &str =
        "flummux: warning: [user-options] lost: environment variable NOWHERE is not set\n";
    let h = Harness::new("env1");
    h.write_default_config("[user-options]\nplace = \"$PLACE\"\nlost = \"$NOWHERE\"\n");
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
    let (status, stderr) = h.run_to_end_with(&new, &[("PLACE", "a#S")]).await;
    assert!(status.success(), "{stderr}");
    assert_eq!(stderr, WARNING);

    let text = "#{@place}|#{E:@place}|#{@own}|#{E:@own}|$PLACE ${PLACE} $$";
    let display = ["display-message", "-p", "-t", "%0", text];
    let shown = "a#S|a#S|$PLACE|$PLACE|$PLACE ${PLACE} $$\n";
    h.script_ok(&["set-option", "-t", "work", "@own", "$PLACE"])
        .await;
    assert_eq!(h.script_ok(&display).await, shown);
    assert_eq!(
        h.script_ok(&["list-sessions", "-F", "$PLACE"]).await,
        "$PLACE\n"
    );
    let print = [
        "new",
        "-d",
        "-P",
        "-F",
        "$PLACE",
        "-s",
        "b",
        "--",
        "/bin/sh",
        "-c",
        READY_THEN_CAT,
    ];
    assert_eq!(h.script_ok(&print).await, "$PLACE\n");

    let elsewhere = [("PLACE", "other"), ("NOWHERE", "set")];
    let (status, stderr) = h.run_to_end_with(&["source-file"], &elsewhere).await;
    assert!(status.success(), "{stderr}");
    assert_eq!(
        stderr, WARNING,
        "the server's environment, not the client's"
    );
    assert_eq!(h.script_ok(&display).await, shown);
    h.stop_server().await;
}

/// Prints two of the variables a session takes from its clients.
const SHOW_ENVIRONMENT: &str =
    r#"printf '[%s|%s]' "${SSH_AUTH_SOCK-none}" "${DISPLAY-none}"; exec cat"#;

/// Waits until a row of `term`'s screen holds `text`.
async fn shows(term: &mut Terminal, text: &str) {
    term.read_until_screen(|rows| rows.iter().any(|row| row.contains(text)))
        .await;
}

/// Regression for #269.
#[tokio::test]
async fn new_panes_have_the_ssh_agent_of_the_client_that_attached_last() {
    let h = Harness::new("env2");
    h.write_default_config(&format!(
        "[options]\ndefault-command = '''{SHOW_ENVIRONMENT}'''\n"
    ));
    let first_login = [("SSH_AUTH_SOCK", "/old"), ("DISPLAY", ":0")];
    let new = ["new", "-d", "-s", "work"];
    let (status, stderr) = h.run_to_end_with(&new, &first_login).await;
    assert!(status.success(), "{stderr}");
    let other = ["new", "-d", "-s", "other"];
    let (status, stderr) = h.run_to_end_with(&other, &[("SSH_AUTH_SOCK", "")]).await;
    assert!(status.success(), "{stderr}");

    let second_login = [("SSH_AUTH_SOCK", "/new")];
    let mut term = h.run_held_with(&["attach-session", "-t", "work"], &second_login);
    shows(&mut term, "[/old|:0]").await;
    h.script_ok(&["new-window", "-t", "work"]).await;
    shows(&mut term, "[/new|none]").await;

    h.script_ok(&["switch-client", "-t", "other"]).await;
    shows(&mut term, "[|none]").await;
    h.script_ok(&["new-window", "-t", "other"]).await;
    shows(&mut term, "[/new|none]").await;
    h.stop_server_under(term).await;
}
