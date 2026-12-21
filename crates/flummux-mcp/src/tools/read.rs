//! The tools that read the multiplexer: `capture-pane`, `list-sessions`,
//! `list-windows`, `list-panes` and `wait-for-output`.

mod capture_pane;
mod list_panes;
mod list_sessions;
mod list_windows;
mod wait_for_output;

use crate::tools::{InvalidParams, Route};

/// What a listing covers, from its `target` and `all` arguments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope<'a> {
    /// What holds the agent's own pane.
    Holding,
    /// What the target names.
    Named(&'a str),
    /// Everything.
    All,
}

/// Reads a listing's `target` and `all`, which tmux's `-t` and `-a` do not
/// allow together.
fn scope(target: Option<&str>, all: bool) -> Result<Scope<'_>, InvalidParams> {
    match (target, all) {
        (Some(_), true) => Err(InvalidParams(
            "all lists everything: leave out target".to_owned(),
        )),
        (Some(target), false) => Ok(Scope::Named(target)),
        (None, true) => Ok(Scope::All),
        (None, false) => Ok(Scope::Holding),
    }
}

/// A listing tool: its parameters, a `target` and `all` described in the
/// listing's own words, and the request they make. With neither argument the
/// scope is `$holding`, with `all` it is `$everything`, and with a target
/// `$named` reads it; `$request` wraps the scope in the request.
macro_rules! listing_tool {
    (
        $tool:ident, $name:literal, $reply:ident,
        description: $description:literal,
        params: { $what:literal, $target:literal, $all:literal },
        scope: ($holding:expr, $named:path, $everything:expr),
        request: $request:path $(,)?
    ) => {
        #[doc = concat!("The `", $name, "` tool.")]
        pub(crate) struct $tool;

        #[doc = $what]
        #[derive(serde::Deserialize, rmcp::schemars::JsonSchema)]
        #[schemars(crate = "rmcp::schemars")]
        #[serde(deny_unknown_fields)]
        pub(crate) struct Params {
            #[doc = $target]
            target: Option<String>,
            #[doc = $all]
            #[serde(default)]
            all: bool,
        }

        impl $crate::tools::Tool for $tool {
            const NAME: &'static str = $name;
            const DESCRIPTION: &'static str = $description;
            const REPLY: $crate::tools::ReplyKind = $crate::tools::ReplyKind::$reply;
            const HINTS: $crate::tools::Hints = $crate::tools::Hints::READS;
            type Params = Params;

            fn request(
                params: Params,
            ) -> Result<flummux_protocol::AgentRequest, $crate::tools::InvalidParams> {
                use $crate::tools::read::{Scope, scope};
                Ok($request(
                    match scope(params.target.as_deref(), params.all)? {
                        Scope::Holding => $holding,
                        Scope::Named(text) => $named(text)?,
                        Scope::All => $everything,
                    },
                ))
            }
        }
    };
}
use listing_tool;

/// The read tools.
pub(super) fn routes() -> Vec<Route> {
    routes_of![
        capture_pane::CapturePane,
        list_sessions::ListSessions,
        list_windows::ListWindows,
        list_panes::ListPanes,
        wait_for_output::WaitForOutput,
    ]
}

/// The helpers the read tools' tests add to the shared ones.
#[cfg(test)]
mod test_support {
    use crate::tools::Tool;
    use crate::tools::test_support::{prepare, request};
    use flummux_protocol::AgentRequest;
    use serde_json::Value;

    /// Checks that each arguments object makes its request.
    pub(super) fn assert_requests<T: Tool>(cases: &[(Value, AgentRequest)]) {
        for (args, expected) in cases {
            assert_eq!(&request::<T>(args), expected, "{args}");
        }
    }

    /// Checks that the tool `T` refuses each arguments object.
    pub(super) fn assert_refused<T: Tool>(cases: &[Value]) {
        for args in cases {
            assert!(prepare::<T>(args).is_err(), "{args} was accepted");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::read::list_panes::ListPanes;
    use crate::tools::read::list_windows::ListWindows;
    use crate::tools::read::test_support::{assert_refused, assert_requests};
    use crate::tools::test_support::prepare;
    use flummux_protocol::{AgentRequest, PanesOf, WindowsOf};
    use serde_json::{Value, json};

    #[test]
    fn listings_read_their_scope() {
        let windows = |scope| AgentRequest::ListWindows { scope };
        let panes = |scope| AgentRequest::ListPanes { scope };
        assert_requests::<ListWindows>(&[
            (json!({}), windows(WindowsOf::Session(None))),
            (
                json!({"target": "$2"}),
                windows(WindowsOf::Session(Some(2))),
            ),
            (json!({"all": true}), windows(WindowsOf::All)),
        ]);
        assert_requests::<ListPanes>(&[
            (json!({}), panes(PanesOf::Window(None))),
            (json!({"target": "@1"}), panes(PanesOf::Window(Some(1)))),
            (json!({"target": "$0"}), panes(PanesOf::Session(Some(0)))),
            (json!({"all": true}), panes(PanesOf::All)),
        ]);
    }

    #[test]
    fn listings_refuse_what_they_cannot_read() {
        assert_refused::<ListWindows>(&[
            json!({"target": "$2", "all": true}),
            json!({"target": "@1"}),
        ]);
        assert_refused::<ListPanes>(&[
            json!({"target": "@1", "all": true}),
            json!({"target": "@x"}),
            json!({"target": "%1"}),
        ]);
        let Err(InvalidParams(message)) = prepare::<ListPanes>(&json!({"target": "%1"})) else {
            panic!("a pane id was accepted");
        };
        assert!(message.contains("window or session"), "{message}");
    }

    #[test]
    fn a_long_target_is_quoted_in_part() {
        let text = crate::tools::test_support::long_text("x");
        let args = json!({ "target": text });
        crate::tools::test_support::assert_quoted_in_part(prepare::<ListPanes>(&args), &text);
    }

    #[test]
    fn scope_reads_target_and_all() {
        assert_eq!(scope(None, false).ok(), Some(Scope::Holding));
        assert_eq!(scope(Some("$1"), false).ok(), Some(Scope::Named("$1")));
        assert_eq!(scope(None, true).ok(), Some(Scope::All));
        let Err(InvalidParams(message)) = scope(Some("$1"), true) else {
            panic!("target with all was accepted");
        };
        assert_eq!(message, "all lists everything: leave out target");
    }

    #[test]
    fn every_read_tool_is_described() {
        let routes = routes();
        let expected = [
            ("capture-pane", vec!["end", "start", "styles", "target"]),
            ("list-sessions", vec![]),
            ("list-windows", vec!["all", "target"]),
            ("list-panes", vec!["all", "target"]),
            (
                "wait-for-output",
                vec![
                    "after",
                    "pattern",
                    "quiet",
                    "target",
                    "timeout",
                    "until_exit",
                ],
            ),
        ];
        assert_eq!(routes.len(), expected.len());
        for (route, (name, expected_names)) in routes.iter().zip(expected) {
            let tool = &route.tool;
            assert_eq!(tool.name, name);
            let schema = &tool.input_schema;
            assert_eq!(schema.get("additionalProperties"), Some(&json!(false)));
            let empty = serde_json::Map::new();
            let properties = schema
                .get("properties")
                .and_then(Value::as_object)
                .unwrap_or(&empty);
            let mut names: Vec<&str> = properties.keys().map(String::as_str).collect();
            names.sort_unstable();
            assert_eq!(names, expected_names, "{name}");
            for (property, body) in properties {
                let description = body["description"].as_str().unwrap_or_default();
                assert!(
                    !description.is_empty(),
                    "{name}: {property} has no description"
                );
            }
            let description = tool.description.as_deref().unwrap_or_default();
            if name == "capture-pane" {
                assert!(description.contains("pane.read"), "{description}");
            }
            if name == "wait-for-output" {
                assert!(description.contains("pane.read"), "{description}");
                assert!(
                    description.contains("starts and ends between two checks is missed"),
                    "{description}"
                );
                assert_eq!(
                    tool.annotations.as_ref().and_then(|a| a.read_only_hint),
                    Some(true)
                );
            }
            if name != "list-sessions" {
                assert!(description.contains("data"), "{description}");
            }
        }
    }
}
