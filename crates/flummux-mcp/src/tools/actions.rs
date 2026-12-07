//! The tools that change the multiplexer. Its `target_params!` and
//! `target_tool!` also build `capture-pane`, a read on one pane.

/// Implements [`params::TargetParams`] for parameters with a `target` field.
macro_rules! target_params {
    ($($params:ty => $kind:ident),* $(,)?) => {$(
        impl crate::tools::actions::params::TargetParams for $params {
            const KIND: crate::tools::IdKind = crate::tools::IdKind::$kind;

            fn target(&self) -> Option<&str> {
                self.target.as_deref()
            }
        }
    )*};
}

/// Defines a tool whose parameters hold a `target`: its type, its name, its
/// parameters, its description and how its request is made from the target
/// (`None` is the agent's own) and the parameters. A tool that does not
/// answer `Done` names its reply after the description.
macro_rules! target_tool {
    (
        $tool:ident, $name:literal, $params:ty, $description:expr,
        |$target:ident, $args:ident| $request:expr
    ) => {
        target_tool!(
            $tool,
            $name,
            $params,
            $description,
            crate::tools::ReplyKind::Done,
            |$target, $args| $request
        );
    };
    (
        $tool:ident, $name:literal, $params:ty, $description:expr, $reply:expr,
        |$target:ident, $args:ident| $request:expr
    ) => {
        #[doc = concat!("The `", $name, "` tool.")]
        pub(crate) struct $tool;

        impl crate::tools::Tool for $tool {
            const NAME: &'static str = $name;
            const DESCRIPTION: &'static str = $description;
            const REPLY: crate::tools::ReplyKind = $reply;
            type Params = $params;

            fn request(
                $args: $params,
            ) -> Result<flummux_protocol::AgentRequest, crate::tools::InvalidParams> {
                use crate::tools::actions::params::{TargetParams, read_target};
                let $target = read_target(<$params as TargetParams>::KIND, $args.target())?;
                $request
            }
        }
    };
}

/// The routes of tools, in the order given.
macro_rules! routes_of {
    ($($tool:ty),* $(,)?) => {
        vec![$(crate::tools::route::<$tool>()),*]
    };
}

mod break_pane;
mod detach_client;
mod display_message;
mod kill_pane;
mod kill_server;
mod kill_session;
mod kill_window;
mod new_session;
mod new_window;
pub(super) mod params;
mod rename_session;
mod rename_window;
mod resize_pane;
mod scroll_pane;
mod select_pane;
mod select_window;
mod source_file;
pub(super) mod split_window;
mod zoom_pane;

use crate::tools::Route;
use break_pane::BreakPane;
use detach_client::DetachClient;
use display_message::DisplayMessage;
use kill_pane::KillPane;
use kill_server::KillServer;
use kill_session::KillSession;
use kill_window::KillWindow;
use new_session::NewSession;
use new_window::NewWindow;
use rename_session::RenameSession;
use rename_window::RenameWindow;
use resize_pane::ResizePane;
use scroll_pane::ScrollPane;
use select_pane::SelectPane;
use select_window::SelectWindow;
use source_file::SourceFile;
use split_window::SplitWindow;
use zoom_pane::ZoomPane;

/// The action tools.
pub(super) fn routes() -> Vec<Route> {
    routes_of![
        NewSession,
        NewWindow,
        SplitWindow,
        SelectPane,
        SelectWindow,
        ResizePane,
        ZoomPane,
        ScrollPane,
        BreakPane,
        KillPane,
        DisplayMessage,
        DetachClient,
        KillSession,
        KillWindow,
        RenameSession,
        RenameWindow,
        KillServer,
        SourceFile,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::{InvalidParams, Prepared};
    use flummux_protocol::{AgentReply, AgentRequest, PaneDirection, PaneStep, SplitAxis};
    use serde_json::{Value, json};
    use std::path::PathBuf;

    const TOOLS: [&str; 18] = [
        "new-session",
        "new-window",
        "split-window",
        "select-pane",
        "select-window",
        "resize-pane",
        "zoom-pane",
        "scroll-pane",
        "break-pane",
        "kill-pane",
        "display-message",
        "detach-client",
        "kill-session",
        "kill-window",
        "rename-session",
        "rename-window",
        "kill-server",
        "source-file",
    ];

    fn the_route(name: &str) -> Route {
        routes()
            .into_iter()
            .find(|route| route.tool.name == name)
            .unwrap_or_else(|| panic!("no tool named {name}"))
    }

    /// Checks a call to the tool `name`.
    pub(super) fn prepare(name: &str, args: &Value) -> Result<Prepared, InvalidParams> {
        the_route(name).prepare(args.as_object().cloned().unwrap())
    }

    /// The request a valid call to the tool `name` makes.
    pub(super) fn request(name: &str, args: &Value) -> AgentRequest {
        match prepare(name, args) {
            Ok(prepared) => prepared.request,
            Err(InvalidParams(message)) => panic!("{name} {args} is invalid: {message}"),
        }
    }

    fn argv(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    fn path(text: &str) -> PathBuf {
        PathBuf::from(text)
    }

    #[test]
    fn every_action_tool_is_listed() {
        let mut listed: Vec<String> = routes()
            .iter()
            .map(|route| route.tool.name.to_string())
            .collect();
        let mut wanted: Vec<String> = TOOLS.iter().map(ToString::to_string).collect();
        listed.sort_unstable();
        wanted.sort_unstable();
        assert_eq!(listed, wanted);
    }

    type Row = (&'static str, Value, AgentRequest);

    fn creating_rows() -> Vec<Row> {
        vec![
            (
                "new-session",
                json!({}),
                AgentRequest::NewSession {
                    name: None,
                    command: None,
                    cwd: None,
                },
            ),
            (
                "new-session",
                json!({"name": "work", "command": ["sh", "-l"], "cwd": "/tmp"}),
                AgentRequest::NewSession {
                    name: Some("work".to_owned()),
                    command: Some(argv(&["sh", "-l"])),
                    cwd: Some(path("/tmp")),
                },
            ),
            (
                "new-window",
                json!({}),
                AgentRequest::NewWindow {
                    session: None,
                    command: None,
                    cwd: None,
                    focus: false,
                },
            ),
            (
                "new-window",
                json!({"target": "$2", "command": ["sh"], "cwd": "/tmp", "focus": true}),
                AgentRequest::NewWindow {
                    session: Some(2),
                    command: Some(argv(&["sh"])),
                    cwd: Some(path("/tmp")),
                    focus: true,
                },
            ),
        ]
    }

    fn pane_rows() -> Vec<Row> {
        vec![
            (
                "select-pane",
                json!({}),
                AgentRequest::SelectPane {
                    pane: None,
                    step: None,
                },
            ),
            (
                "select-pane",
                json!({"target": "%2", "step": "last"}),
                AgentRequest::SelectPane {
                    pane: Some(2),
                    step: Some(PaneStep::Last),
                },
            ),
            (
                "select-pane",
                json!({"step": "left"}),
                AgentRequest::SelectPane {
                    pane: None,
                    step: Some(PaneStep::Towards(PaneDirection::Left)),
                },
            ),
            (
                "select-pane",
                json!({"step": "next"}),
                AgentRequest::SelectPane {
                    pane: None,
                    step: Some(PaneStep::Next),
                },
            ),
            (
                "select-pane",
                json!({"step": "previous"}),
                AgentRequest::SelectPane {
                    pane: None,
                    step: Some(PaneStep::Previous),
                },
            ),
            (
                "select-window",
                json!({}),
                AgentRequest::SelectWindow { window: None },
            ),
            (
                "select-window",
                json!({"target": "@4"}),
                AgentRequest::SelectWindow { window: Some(4) },
            ),
            (
                "resize-pane",
                json!({"direction": "up"}),
                AgentRequest::ResizePane {
                    pane: None,
                    direction: PaneDirection::Up,
                    cells: 1,
                },
            ),
            (
                "resize-pane",
                json!({"target": "%1", "direction": "right", "cells": 65535}),
                AgentRequest::ResizePane {
                    pane: Some(1),
                    direction: PaneDirection::Right,
                    cells: u16::MAX,
                },
            ),
        ]
    }

    fn window_rows() -> Vec<Row> {
        vec![
            (
                "zoom-pane",
                json!({}),
                AgentRequest::ZoomPane { window: None },
            ),
            (
                "zoom-pane",
                json!({"target": "@1"}),
                AgentRequest::ZoomPane { window: Some(1) },
            ),
            (
                "scroll-pane",
                json!({"lines": 5}),
                AgentRequest::ScrollPane {
                    pane: None,
                    lines: 5,
                },
            ),
            (
                "scroll-pane",
                json!({"target": "%3", "lines": -2_147_483_648_i64}),
                AgentRequest::ScrollPane {
                    pane: Some(3),
                    lines: i32::MIN,
                },
            ),
            (
                "break-pane",
                json!({}),
                AgentRequest::BreakPane {
                    pane: None,
                    focus: false,
                },
            ),
            (
                "break-pane",
                json!({"target": "%3", "focus": true}),
                AgentRequest::BreakPane {
                    pane: Some(3),
                    focus: true,
                },
            ),
            (
                "kill-pane",
                json!({}),
                AgentRequest::KillPane { pane: None },
            ),
            (
                "kill-pane",
                json!({"target": "%9"}),
                AgentRequest::KillPane { pane: Some(9) },
            ),
        ]
    }

    fn session_rows() -> Vec<Row> {
        vec![
            (
                "display-message",
                json!({"text": "hi"}),
                AgentRequest::DisplayMessage {
                    session: None,
                    text: "hi".to_owned(),
                },
            ),
            (
                "display-message",
                json!({"target": "$1", "text": "hi"}),
                AgentRequest::DisplayMessage {
                    session: Some(1),
                    text: "hi".to_owned(),
                },
            ),
            (
                "detach-client",
                json!({}),
                AgentRequest::DetachClient { session: None },
            ),
            (
                "detach-client",
                json!({"target": "$1"}),
                AgentRequest::DetachClient { session: Some(1) },
            ),
            (
                "kill-session",
                json!({}),
                AgentRequest::KillSession { session: None },
            ),
            (
                "kill-session",
                json!({"target": "$0"}),
                AgentRequest::KillSession { session: Some(0) },
            ),
            (
                "kill-window",
                json!({}),
                AgentRequest::KillWindow { window: None },
            ),
            (
                "kill-window",
                json!({"target": "@2"}),
                AgentRequest::KillWindow { window: Some(2) },
            ),
        ]
    }

    fn other_rows() -> Vec<Row> {
        vec![
            (
                "rename-session",
                json!({"name": "n"}),
                AgentRequest::RenameSession {
                    session: None,
                    name: "n".to_owned(),
                },
            ),
            (
                "rename-session",
                json!({"target": "$3", "name": "n"}),
                AgentRequest::RenameSession {
                    session: Some(3),
                    name: "n".to_owned(),
                },
            ),
            (
                "rename-window",
                json!({"name": "n"}),
                AgentRequest::RenameWindow {
                    window: None,
                    name: "n".to_owned(),
                },
            ),
            (
                "rename-window",
                json!({"target": "@3", "name": "n"}),
                AgentRequest::RenameWindow {
                    window: Some(3),
                    name: "n".to_owned(),
                },
            ),
            ("kill-server", json!({}), AgentRequest::KillServer),
            (
                "source-file",
                json!({}),
                AgentRequest::SourceFile { path: None },
            ),
            (
                "source-file",
                json!({"path": "/c.toml"}),
                AgentRequest::SourceFile {
                    path: Some(path("/c.toml")),
                },
            ),
            (
                "split-window",
                json!({}),
                AgentRequest::SplitPane {
                    pane: None,
                    axis: SplitAxis::TopBottom,
                    command: None,
                    cwd: None,
                    focus: false,
                },
            ),
        ]
    }

    #[test]
    fn defaults_and_every_parameter_map() {
        let rows = [
            creating_rows(),
            pane_rows(),
            window_rows(),
            session_rows(),
            other_rows(),
        ];
        for (tool, args, expected) in rows.into_iter().flatten() {
            assert_eq!(request(tool, &args), expected, "{tool} {args}");
        }
    }

    #[test]
    fn bad_parameters_are_invalid() {
        let table = [
            ("kill-pane", json!({"target": "@1"})),
            ("select-pane", json!({"target": "$1"})),
            ("resize-pane", json!({"target": "@1", "direction": "up"})),
            ("scroll-pane", json!({"target": "@1", "lines": 1})),
            ("break-pane", json!({"target": "@1"})),
            ("zoom-pane", json!({"target": "%1"})),
            ("select-window", json!({"target": "%1"})),
            ("kill-window", json!({"target": "$1"})),
            ("rename-window", json!({"target": "%1", "name": "n"})),
            ("new-window", json!({"target": "%1"})),
            ("kill-session", json!({"target": "%1"})),
            ("detach-client", json!({"target": "@1"})),
            ("display-message", json!({"target": "%1", "text": "t"})),
            ("rename-session", json!({"target": "@1", "name": "n"})),
            ("kill-pane", json!({"tagret": "%1"})),
            ("kill-server", json!({"force": true})),
            ("new-session", json!({"nam": "x"})),
            ("resize-pane", json!({"direction": "up", "cells": 65536})),
            ("resize-pane", json!({"direction": "up", "cells": -1})),
            ("scroll-pane", json!({"lines": 2_147_483_648_i64})),
            ("resize-pane", json!({})),
            ("resize-pane", json!({"direction": "sideways"})),
            ("scroll-pane", json!({})),
            ("display-message", json!({})),
            ("rename-session", json!({})),
            ("rename-window", json!({})),
            ("select-pane", json!({"step": "up-left"})),
            ("new-session", json!({"cwd": "rel"})),
            ("new-window", json!({"cwd": "rel"})),
            ("new-session", json!({"command": []})),
            ("new-window", json!({"command": [""]})),
            ("source-file", json!({"path": "~/c.toml"})),
            ("source-file", json!({"path": "c.toml"})),
        ];
        for (tool, args) in table {
            assert!(prepare(tool, &args).is_err(), "{tool} accepted {args}");
        }
    }

    #[test]
    fn every_parameter_is_described_and_unknown_ones_refused() {
        for route in routes() {
            let schema = &route.tool.input_schema;
            let name = &route.tool.name;
            assert_eq!(
                schema.get("additionalProperties"),
                Some(&json!(false)),
                "{name}"
            );
            let properties = schema.get("properties").and_then(Value::as_object);
            for (property, body) in properties.into_iter().flatten() {
                let description = body["description"].as_str().unwrap_or_default();
                assert!(
                    !description.is_empty(),
                    "{name}: {property} has no description"
                );
            }
        }
    }

    #[test]
    fn descriptions_name_their_kind() {
        let table = [
            ("new-session", "session.new"),
            ("new-window", "window.new"),
            ("new-window", "window.focus"),
            ("split-window", "pane.split"),
            ("split-window", "pane.focus"),
            ("select-pane", "pane.focus"),
            ("select-window", "window.focus"),
            ("resize-pane", "pane.resize"),
            ("zoom-pane", "pane.zoom"),
            ("scroll-pane", "pane.scroll"),
            ("break-pane", "pane.break"),
            ("break-pane", "window.focus"),
            ("kill-pane", "pane.kill"),
            ("display-message", "client.message"),
            ("detach-client", "client.detach"),
            ("kill-session", "session.kill"),
            ("kill-window", "window.kill"),
            ("rename-session", "session.rename"),
            ("rename-window", "window.rename"),
            ("kill-server", "server.kill"),
            ("source-file", "config.reload"),
            ("source-file", "confirmation"),
        ];
        for (tool, kind) in table {
            let description = the_route(tool).tool.description.unwrap_or_default();
            assert!(description.contains(kind), "{tool}: {description}");
        }
    }

    #[test]
    fn each_tool_expects_its_reply() {
        let created = AgentReply::PaneCreated { pane: 1 };
        for name in TOOLS {
            let finish = the_route(name)
                .prepare(valid_arguments(name))
                .unwrap()
                .finish;
            let (reply, json) = match name {
                "new-session" => (
                    AgentReply::SessionCreated {
                        session: 1,
                        window: 2,
                        pane: 3,
                    },
                    json!({"session": "$1", "window": "@2", "pane": "%3"}),
                ),
                "new-window" | "break-pane" => (
                    AgentReply::WindowCreated { window: 2, pane: 3 },
                    json!({"window": "@2", "pane": "%3"}),
                ),
                "split-window" => (created.clone(), json!({"pane": "%1"})),
                _ => (AgentReply::Done, json!({})),
            };
            assert_eq!(finish(reply), Ok(json), "{name}");
            let wrong = if name == "split-window" {
                AgentReply::Done
            } else {
                created.clone()
            };
            let Err(message) = finish(wrong) else {
                panic!("{name} took a reply it does not expect");
            };
            assert!(message.contains(name), "{message}");
        }
    }

    fn valid_arguments(name: &str) -> serde_json::Map<String, Value> {
        let args = match name {
            "resize-pane" => json!({"direction": "up"}),
            "scroll-pane" => json!({"lines": 1}),
            "display-message" => json!({"text": "t"}),
            "rename-session" | "rename-window" => json!({"name": "n"}),
            _ => json!({}),
        };
        args.as_object().cloned().unwrap()
    }
}
