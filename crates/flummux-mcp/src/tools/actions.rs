//! The tools that change the multiplexer.

/// Implements `From<$from> for $to`, for a choice the agent names that
/// mirrors a choice of the protocol: each variant in brackets, if there are
/// any, is the `$wrap` of the `$inner` variant of the same name, and each
/// other variant is the `$to` variant of the same name.
macro_rules! steps_from {
    ($from:ident => $to:ident, $($plain:ident),+ $(,)?) => {
        impl From<$from> for $to {
            fn from(value: $from) -> $to {
                match value {
                    $($from::$plain => $to::$plain,)+
                }
            }
        }
    };
    (
        $from:ident => $to:ident,
        $wrap:ident($inner:ident) [$($wrapped:ident),+ $(,)?],
        $($plain:ident),+ $(,)?
    ) => {
        impl From<$from> for $to {
            fn from(value: $from) -> $to {
                match value {
                    $($from::$wrapped => $to::$wrap($inner::$wrapped),)+
                    $($from::$plain => $to::$plain,)+
                }
            }
        }
    };
}

mod break_pane;
mod detach_client;
mod display_message;
mod highlight_pane;
mod join_pane;
mod kill_pane;
mod kill_server;
mod kill_session;
mod kill_window;
mod new_session;
mod new_window;
mod params;
mod rename_session;
mod rename_window;
mod resize_pane;
mod respawn_pane;
mod rotate_window;
mod scroll_pane;
mod select_layout;
mod select_pane;
mod select_window;
mod set_option;
mod source_file;
mod split_window;
mod swap_pane;
mod zoom_pane;

use crate::tools::Route;
use break_pane::BreakPane;
use detach_client::DetachClient;
use display_message::DisplayMessage;
use highlight_pane::HighlightPane;
use join_pane::JoinPane;
use kill_pane::KillPane;
use kill_server::KillServer;
use kill_session::KillSession;
use kill_window::KillWindow;
use new_session::NewSession;
use new_window::NewWindow;
use rename_session::RenameSession;
use rename_window::RenameWindow;
use resize_pane::ResizePane;
use respawn_pane::RespawnPane;
use rotate_window::RotateWindow;
use scroll_pane::ScrollPane;
use select_layout::SelectLayout;
use select_pane::SelectPane;
use select_window::SelectWindow;
use set_option::SetOption;
use source_file::SourceFile;
use split_window::SplitWindow;
use swap_pane::SwapPane;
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
        JoinPane,
        KillPane,
        DisplayMessage,
        DetachClient,
        KillSession,
        KillWindow,
        RenameSession,
        RenameWindow,
        KillServer,
        SourceFile,
        SelectLayout,
        SwapPane,
        RotateWindow,
        RespawnPane,
        HighlightPane,
        SetOption,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::{InvalidParams, Prepared};
    use flummux_protocol::{
        AgentReply, AgentRequest, LayoutStep, PaneDirection, PaneStep, PresetLayout, SplitAxis,
        SwapWith,
    };
    use serde_json::{Value, json};
    use std::path::PathBuf;

    const TOOLS: [&str; 25] = [
        "new-session",
        "new-window",
        "split-window",
        "select-pane",
        "select-window",
        "resize-pane",
        "zoom-pane",
        "scroll-pane",
        "break-pane",
        "join-pane",
        "kill-pane",
        "display-message",
        "detach-client",
        "kill-session",
        "kill-window",
        "rename-session",
        "rename-window",
        "kill-server",
        "source-file",
        "select-layout",
        "swap-pane",
        "rotate-window",
        "respawn-pane",
        "highlight-pane",
        "set-option",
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
                "join-pane",
                json!({"beside": "%1"}),
                AgentRequest::JoinPane {
                    pane: None,
                    beside: 1,
                    axis: SplitAxis::TopBottom,
                    focus: false,
                },
            ),
            (
                "join-pane",
                json!({"target": "%3", "beside": "%0", "direction": "horizontal", "focus": true}),
                AgentRequest::JoinPane {
                    pane: Some(3),
                    beside: 0,
                    axis: SplitAxis::LeftRight,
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

    fn arrange_rows() -> Vec<Row> {
        let preset = |preset| LayoutStep::Preset(preset);
        let layout = |window, layout| AgentRequest::SelectLayout { window, layout };
        let swap = |pane, with, focus| AgentRequest::SwapPane { pane, with, focus };
        let rotate = |window, down| AgentRequest::RotateWindow { window, down };
        vec![
            (
                "select-layout",
                json!({"target": "@1", "layout": "main-vertical-mirrored"}),
                layout(Some(1), preset(PresetLayout::MainVerticalMirrored)),
            ),
            (
                "select-layout",
                json!({"layout": "next"}),
                layout(None, LayoutStep::Next),
            ),
            (
                "select-layout",
                json!({"layout": "previous"}),
                layout(None, LayoutStep::Previous),
            ),
            (
                "swap-pane",
                json!({"target": "%2", "with": "%1"}),
                swap(Some(2), SwapWith::Pane(1), false),
            ),
            (
                "swap-pane",
                json!({"with": "previous", "focus": true}),
                swap(None, SwapWith::Previous, true),
            ),
            (
                "swap-pane",
                json!({"with": "next", "focus": false}),
                swap(None, SwapWith::Next, false),
            ),
            ("rotate-window", json!({}), rotate(None, false)),
            (
                "rotate-window",
                json!({"target": "@3", "direction": "down"}),
                rotate(Some(3), true),
            ),
            (
                "rotate-window",
                json!({"direction": "up"}),
                rotate(None, false),
            ),
        ]
    }

    #[test]
    fn select_layout_names_every_preset_as_tmux_does() {
        use PresetLayout::*;
        let names = [
            ("even-horizontal", EvenHorizontal),
            ("even-vertical", EvenVertical),
            ("main-horizontal", MainHorizontal),
            ("main-horizontal-mirrored", MainHorizontalMirrored),
            ("main-vertical", MainVertical),
            ("main-vertical-mirrored", MainVerticalMirrored),
            ("tiled", Tiled),
        ];
        for (name, preset) in names {
            let expected = AgentRequest::SelectLayout {
                window: None,
                layout: LayoutStep::Preset(preset),
            };
            assert_eq!(request("select-layout", &json!({"layout": name})), expected);
        }
    }

    #[test]
    fn a_swap_partner_that_is_not_a_pane_names_a_pane_id() {
        let Err(InvalidParams(message)) = prepare("swap-pane", &json!({"with": "@1"})) else {
            panic!("swap-pane took a window id as the pane to swap with");
        };
        assert!(message.contains("a window id, not a pane id"), "{message}");
    }

    fn session_rows() -> Vec<Row> {
        vec![
            (
                "display-message",
                json!({"text": "hi"}),
                AgentRequest::DisplayMessage {
                    session: None,
                    text: "hi".to_owned(),
                    kind: None,
                    position: None,
                    display_time_ms: None,
                },
            ),
            (
                "display-message",
                json!({"target": "$1", "text": "hi"}),
                AgentRequest::DisplayMessage {
                    session: Some(1),
                    text: "hi".to_owned(),
                    kind: None,
                    position: None,
                    display_time_ms: None,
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
    fn a_long_relative_path_is_quoted_in_part() {
        let text = crate::tools::test_support::long_text("relative/");
        for (tool, param) in [
            ("new-session", "cwd"),
            ("new-window", "cwd"),
            ("split-window", "cwd"),
            ("respawn-pane", "cwd"),
            ("source-file", "path"),
        ] {
            let args = json!({ param: text });
            crate::tools::test_support::assert_quoted_in_part(prepare(tool, &args), &text);
            let absolute = format!("/{text}");
            assert!(prepare(tool, &json!({ param: absolute })).is_ok(), "{tool}");
            assert!(prepare(tool, &json!({})).is_ok(), "{tool}");
        }
    }

    #[test]
    fn defaults_and_every_parameter_map() {
        let rows = [
            creating_rows(),
            pane_rows(),
            window_rows(),
            arrange_rows(),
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
            ("join-pane", json!({})),
            ("join-pane", json!({"beside": "@1"})),
            ("join-pane", json!({"target": "@1", "beside": "%1"})),
            ("join-pane", json!({"beside": "%1", "direction": "up"})),
            ("zoom-pane", json!({"target": "%1"})),
            ("select-window", json!({"target": "%1"})),
            ("kill-window", json!({"target": "$1"})),
            ("rename-window", json!({"target": "%1", "name": "n"})),
            ("new-window", json!({"target": "%1"})),
            ("kill-session", json!({"target": "%1"})),
            ("detach-client", json!({"target": "@1"})),
            ("display-message", json!({"target": "%1", "text": "t"})),
            ("rename-session", json!({"target": "@1", "name": "n"})),
            ("select-layout", json!({"target": "%1", "layout": "next"})),
            ("select-layout", json!({"layout": "even-h"})),
            ("select-layout", json!({"layout": "Tiled"})),
            ("select-layout", json!({})),
            ("swap-pane", json!({"target": "@1", "with": "next"})),
            ("swap-pane", json!({"with": "nxt"})),
            ("swap-pane", json!({"with": "@1"})),
            ("swap-pane", json!({"with": "%1", "focus": "yes"})),
            ("swap-pane", json!({})),
            ("rotate-window", json!({"target": "%1"})),
            ("rotate-window", json!({"direction": "sideways"})),
            ("rotate-window", json!({"direction": "left"})),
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
            ("display-message", json!({"text": "t", "type": "bar"})),
            ("display-message", json!({"text": "t", "type": "Box"})),
            ("display-message", json!({"text": "t", "position": "left"})),
            ("display-message", json!({"text": "t", "display_time": -1})),
            (
                "display-message",
                json!({"text": "t", "display_time": 4_294_967_296_i64}),
            ),
            ("display-message", json!({"text": "t", "takes_input": true})),
            ("display-message", json!({"text": "t", "title": "x"})),
            ("rename-session", json!({})),
            (
                "set-option",
                json!({"target": "@1", "name": "@x", "value": "1"}),
            ),
            ("set-option", json!({})),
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
            ("join-pane", "pane.join"),
            ("join-pane", "pane.focus"),
            ("join-pane", "window.focus"),
            ("kill-pane", "pane.kill"),
            ("respawn-pane", "pane.respawn"),
            ("highlight-pane", "pane.highlight"),
            ("display-message", "client.message"),
            ("detach-client", "client.detach"),
            ("kill-session", "session.kill"),
            ("kill-window", "window.kill"),
            ("select-layout", "window.layout"),
            ("rotate-window", "window.layout"),
            ("rotate-window", "pane.focus"),
            ("swap-pane", "pane.swap"),
            ("swap-pane", "pane.focus"),
            ("rename-session", "session.rename"),
            ("rename-window", "window.rename"),
            ("set-option", "session.option"),
            ("set-option", "session.kill"),
            ("detach-client", "session.kill"),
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
            "join-pane" => json!({"beside": "%1"}),
            "select-layout" => json!({"layout": "tiled"}),
            "swap-pane" => json!({"with": "next"}),
            "set-option" => json!({"name": "@x", "value": "1"}),
            _ => json!({}),
        };
        args.as_object().cloned().unwrap()
    }
}
