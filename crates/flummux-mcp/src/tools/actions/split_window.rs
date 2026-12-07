//! `split-window`: splits a pane and starts a command in the new pane.

use super::params::check_spawn;
use crate::tools::{Hints, ReplyKind};
use flummux_protocol::{AgentRequest, SplitAxis};
use rmcp::schemars::JsonSchema;
use serde::Deserialize;
use std::path::PathBuf;

/// Where to split, and what to run in the new pane.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {
    /// The pane to split, by its id, like "%3". Defaults to the pane this
    /// agent runs in.
    target: Option<String>,
    /// Where the new pane goes: "vertical" puts it below the pane (tmux
    /// `split-window -v`), "horizontal" to its right (tmux `split-window -h`).
    /// Defaults to "vertical".
    #[serde(default)]
    direction: Direction,
    /// The program to run in the new pane and its arguments, like
    /// `["vim", "notes.txt"]`. It is run directly, not through a shell, as the
    /// user who owns the flummux server, and must not be empty. Defaults to
    /// the default command (`default-command`, or the default shell when that
    /// is empty).
    command: Option<Vec<String>>,
    /// The absolute path of the directory the new pane starts in. Defaults to
    /// the session's working directory.
    cwd: Option<PathBuf>,
    /// Whether the new pane becomes the active pane. Defaults to false, unlike
    /// the command line's `split-window`, which focuses the new pane. Focusing
    /// is refused unless the person's `[agents]` policy allows `pane.focus`.
    #[serde(default)]
    focus: bool,
}

/// Where the new pane goes.
#[derive(Default, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "lowercase")]
enum Direction {
    /// Below the pane being split.
    #[default]
    Vertical,
    /// To the right of the pane being split.
    Horizontal,
}

target_params!(Params => Pane);

target_tool!(
    SplitWindow,
    "split-window",
    Params,
    "Splits a flummux pane in two and starts a command in the new pane. Returns the new pane's id, \
     like {\"pane\": \"%5\"}. Kind pane.split: allowed by default; focusing the new pane also \
     needs pane.focus.",
    reply: ReplyKind::PaneCreated,
    hints: Hints::DESTROYS,
    |target, params| {
        let (command, cwd) = check_spawn(params.command, params.cwd)?;
        Ok(AgentRequest::SplitPane {
            pane: target,
            axis: match params.direction {
                Direction::Vertical => SplitAxis::TopBottom,
                Direction::Horizontal => SplitAxis::LeftRight,
            },
            command,
            cwd,
            focus: params.focus,
        })
    }
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::actions::tests;
    use crate::tools::{InvalidParams, Prepared};
    use flummux_protocol::{AgentReply, AgentRequest, SplitAxis};
    use serde_json::{Value, json};
    use std::path::PathBuf;

    fn prepare(args: &Value) -> Result<Prepared, InvalidParams> {
        tests::prepare("split-window", args)
    }

    fn request(args: &Value) -> AgentRequest {
        tests::request("split-window", args)
    }

    #[test]
    fn defaults_split_below_without_taking_focus() {
        assert_eq!(
            request(&json!({})),
            AgentRequest::SplitPane {
                pane: None,
                axis: SplitAxis::TopBottom,
                command: None,
                cwd: None,
                focus: false,
            }
        );
    }

    #[test]
    fn every_parameter_maps() {
        let args = json!({
            "target": "%2",
            "direction": "horizontal",
            "command": ["vim", "notes.txt"],
            "cwd": "/tmp",
            "focus": true,
        });
        assert_eq!(
            request(&args),
            AgentRequest::SplitPane {
                pane: Some(2),
                axis: SplitAxis::LeftRight,
                command: Some(vec!["vim".to_owned(), "notes.txt".to_owned()]),
                cwd: Some(PathBuf::from("/tmp")),
                focus: true,
            }
        );
        let AgentRequest::SplitPane { axis, .. } = request(&json!({"direction": "vertical"}))
        else {
            panic!("split-window made another request");
        };
        assert_eq!(axis, SplitAxis::TopBottom);
    }

    #[test]
    fn bad_parameters_are_invalid() {
        for args in [
            json!({"target": "@1"}),
            json!({"target": 3}),
            json!({"cwd": "relative/dir"}),
            json!({"command": []}),
            json!({"command": [""]}),
            json!({"command": ["", "arg"]}),
            json!({"direction": "up"}),
            json!({"focus": "yes"}),
            json!({"tagret": "%1"}),
        ] {
            assert!(prepare(&args).is_err(), "{args} was accepted");
        }
    }

    #[test]
    fn pane_created_is_the_new_pane_in_display_form() {
        let Ok(prepared) = prepare(&json!({})) else {
            panic!("the defaults are invalid");
        };
        assert_eq!(
            (prepared.finish)(AgentReply::PaneCreated { pane: 5 }),
            Ok(json!({"pane": "%5"}))
        );
    }

    #[test]
    fn every_parameter_is_described() {
        let tool = crate::tools::route::<SplitWindow>().tool;
        assert_eq!(tool.name, "split-window");
        let schema = &tool.input_schema;
        assert_eq!(schema.get("additionalProperties"), Some(&json!(false)));
        let properties = schema["properties"].as_object().unwrap();
        let mut names: Vec<&str> = properties.keys().map(String::as_str).collect();
        names.sort_unstable();
        assert_eq!(names, ["command", "cwd", "direction", "focus", "target"]);
        for (name, property) in properties {
            let description = property["description"].as_str().unwrap_or_default();
            assert!(!description.is_empty(), "{name} has no description");
        }
        let focus = properties["focus"]["description"].as_str().unwrap();
        assert!(focus.contains("pane.focus"), "{focus}");
    }
}
