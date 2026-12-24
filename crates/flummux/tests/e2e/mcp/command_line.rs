//! `[agents] command-line` end to end, with real processes: `flummux
//! <command>` run in a pane an agent made and by an agent's own processes is
//! refused, and run by a person beside the agent it works.

use std::fs;

use super::{assert_made, assert_ok, capture_showing, start_session};
use crate::harness::{Bridge, Harness};

const FLUMMUX: &str = env!("CARGO_BIN_EXE_flummux");
/// The socket name of the test that names its server on the command line.
const DENIED: &str = "mcp-cli-denied";
/// What an agent host writes to its bridge up to its first tool call, which
/// is request 2: the bridge says hello to the server when it is called.
const REQUESTS: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"e2e-host","version":"1"}}}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"list-sessions","arguments":{}}}
"#;

/// What a process in the agent's pane `pane` is told on stderr.
fn refused_in(pane: &str) -> String {
    format!(
        "flummux: command line refused: this process belongs to an agent's pane ({pane}); \
         use the flummux MCP tools ([agents] command-line = \"deny\")\n"
    )
}

/// Has the agent on `bridge` split `%0` into the pane `made`, which runs the
/// shell command `command` once the split is answered, and so once the server
/// knows the pane's process, and waits until the pane shows how it exited, as
/// `status=<status>`.
async fn run_in_split(h: &Harness, bridge: &mut Bridge, made: &str, command: &str, status: u8) {
    assert!(!command.contains(['"', '\\']), "not JSON text: {command}");
    let script = format!("read _; {command}; echo status=$?; exec cat");
    let split = format!(r#"{{"target":"%0","command":["/bin/sh","-c","{script}"]}}"#);
    assert_made(&bridge.split(&split).await, made);
    let enter = format!(r#"{{"target":"{made}","keys":[{{"key":"Enter"}}]}}"#);
    assert_ok(&bridge.call("send-keys", &enter).await);
    capture_showing(h, made, &format!("status={status}")).await;
}

/// The ids of the panes there are, one line each.
async fn pane_ids(h: &Harness) -> String {
    h.script_ok(&["list-panes", "-a", "-F", "#{pane_id}"]).await
}

/// Types `line` and Enter into the one pane there is, as a person would.
async fn type_line(h: &Harness, line: &str) {
    h.script_ok(&["send-keys", line, "Enter"]).await;
}

#[tokio::test]
async fn an_agents_pane_cannot_run_the_command_line() {
    let h = Harness::new(DENIED);
    start_session(&h).await;
    let mut bridge = h.bridge();
    bridge.initialize().await;
    let anonymous = format!("env -u FLUMMUX_PANE {FLUMMUX} -L {DENIED}");
    for (made, flummux) in [("%1", FLUMMUX), ("%2", anonymous.as_str())] {
        let told = h.dir.path().join(made);
        let kill = format!("{flummux} kill-pane -t %0 2>'{}'", told.display());
        run_in_split(&h, &mut bridge, made, &kill, 1).await;
        let told = fs::read_to_string(told).expect("read what it was told");
        assert_eq!(told, refused_in(made));
    }
    let panes = pane_ids(&h).await;
    assert!(panes.lines().any(|pane| pane == "%0"), "{panes}");
}

#[tokio::test]
async fn allow_restores_the_command_line() {
    let h = Harness::new("mcp-cli-allowed");
    h.write_default_config("[agents]\ncommand-line = \"allow\"\nwarning = false\n");
    start_session(&h).await;
    let mut bridge = h.bridge();
    bridge.initialize().await;
    let kill = format!("{FLUMMUX} kill-pane -t %0");
    run_in_split(&h, &mut bridge, "%1", &kill, 0).await;
    assert_eq!(pane_ids(&h).await, "%1\n");
}

/// The host is a job of the person's shell, as an agent started at a prompt
/// is. Its bridge's input stays open, on a FIFO nobody writes to, so that the
/// agent is still connected when the person's own command runs.
#[tokio::test]
async fn a_persons_shell_beside_an_agent_still_runs_commands() {
    let h = Harness::new("mcp-cli-beside");
    h.new_detached_session("work", "exec /bin/sh -i").await;
    let host = format!(
        r#"mkfifo hold answers
cat requests hold | {FLUMMUX} mcp >answers &
exec 3<answers
while read -r answer <&3; do
    case $answer in *'"id":2,'*) break ;; esac
done
{FLUMMUX} rename-session agent 2>refused
echo agent=$?
wait
"#
    );
    fs::write(h.dir.path().join("requests"), REQUESTS).expect("write the requests");
    fs::write(h.dir.path().join("host.sh"), host).expect("write the host");

    type_line(&h, "sh host.sh &").await;
    capture_showing(&h, "%0", "agent=1").await;
    type_line(
        &h,
        &format!("{FLUMMUX} rename-session person; echo person=$?"),
    )
    .await;
    capture_showing(&h, "%0", "person=0").await;

    let list = ["list-sessions", "-F", "#{session_name}"];
    assert_eq!(h.script_ok(&list).await, "person\n");
    let refused = fs::read_to_string(h.dir.path().join("refused")).expect("read the refusal");
    assert_eq!(
        refused,
        "flummux: command line refused: this process belongs to agent 0; \
         use the flummux MCP tools ([agents] command-line = \"deny\")\n"
    );
    type_line(&h, ": >hold; wait; echo ended=$?").await;
    capture_showing(&h, "%0", "ended=0").await;
}
