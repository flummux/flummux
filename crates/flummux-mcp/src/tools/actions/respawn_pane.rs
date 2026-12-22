//! `respawn-pane`: starts a new process in a pane.

use crate::tools::ReplyKind;
use flummux_protocol::AgentRequest;
use rmcp::schemars::JsonSchema;
use serde::Deserialize;
use std::path::PathBuf;

/// Which pane, and what to start in it.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {
    /// The pane, by its id, like "%3". Defaults to the pane this agent runs
    /// in.
    target: Option<String>,
    /// Whether a program still running in the pane is hung up first, as
    /// tmux's `respawn-pane -k` does; the new one starts once it has exited.
    /// Defaults to false: a pane whose program still runs is refused.
    #[serde(default)]
    kill: bool,
    /// The program to start and its arguments, like `["make", "test"]`. It is
    /// run directly, not through a shell, as the user who owns the flummux
    /// server, and must not be empty. Defaults to the command the pane last
    /// started.
    command: Option<Vec<String>>,
    /// The absolute path of the directory the program starts in. It must
    /// exist. Defaults to the directory the pane was last given.
    cwd: Option<PathBuf>,
}

target_params!(Params => Pane);

spawn_tool!(
    RespawnPane,
    "respawn-pane",
    Params,
    concat!(
        "Starts a new process in a flummux pane, on a fresh screen at the pane's size: in a pane \
            whose program has exited and was kept (remain-on-exit; list-panes shows it dead), \
            or, with kill, in one whose program still runs, which is hung up first. \
            Returns {} once the new process has started. Kind pane.respawn: allowed on panes \
            this agent created, denied on others by default; kill on a pane whose program \
            runs is also judged as pane.kill. A cwd that cannot be used is an error and stops \
            nothing: a program that still runs is left running, even with kill. A program that \
            cannot start leaves the pane dead. ",
        missing_target!(pane),
    ),
    reply: ReplyKind::Done,
    |target, params, command, cwd| {
        Ok(AgentRequest::RespawnPane {
            pane: target,
            kill: params.kill,
            command,
            cwd,
        })
    }
);

#[cfg(test)]
mod tests {
    use super::RespawnPane;
    use crate::tools::Tool;
    use crate::tools::actions::tests::{prepare, request};
    use flummux_protocol::AgentRequest;
    use serde_json::json;
    use std::path::PathBuf;

    #[test]
    fn defaults_run_the_panes_last_command_again() {
        assert_eq!(
            request("respawn-pane", &json!({})),
            AgentRequest::RespawnPane {
                pane: None,
                kill: false,
                command: None,
                cwd: None,
            }
        );
    }

    #[test]
    fn every_parameter_maps() {
        let args = json!({
            "target": "%2",
            "kill": true,
            "command": ["make", "test"],
            "cwd": "/srv",
        });
        assert_eq!(
            request("respawn-pane", &args),
            AgentRequest::RespawnPane {
                pane: Some(2),
                kill: true,
                command: Some(vec!["make".to_owned(), "test".to_owned()]),
                cwd: Some(PathBuf::from("/srv")),
            }
        );
    }

    #[test]
    fn the_description_says_what_a_bad_cwd_does() {
        let description = RespawnPane::DESCRIPTION;
        let says = "A cwd that cannot be used is an error and stops nothing";
        assert!(description.contains(says), "{description}");
    }

    #[test]
    fn bad_parameters_are_invalid() {
        for args in [
            json!({"command": []}),
            json!({"cwd": "rel"}),
            json!({"target": "@1"}),
            json!({"kil": true}),
        ] {
            let prepared = prepare("respawn-pane", &args);
            assert!(prepared.is_err(), "{args} was accepted");
        }
    }
}
