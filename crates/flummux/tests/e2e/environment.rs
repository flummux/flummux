//! The formats of the config read the environment of the server, and no
//! other format does.

use crate::harness::{Harness, READY_THEN_CAT};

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
