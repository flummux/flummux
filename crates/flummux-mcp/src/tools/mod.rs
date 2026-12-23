//! The agent tools: what each takes, the request it becomes, and what its
//! reply means to the agent.
//!
//! A tool is one file holding a [`Tool`] implementation. It never sees the
//! server's socket, the request ids or the MCP transport. Registering a tool
//! is one entry in the `routes` of its group, such as `actions` or `read`, which
//! [`routes`] joins.

#[macro_use]
mod target;

mod actions;
mod buffers;
mod input;
mod questions;
mod read;
mod reply;
mod seconds;

use flummux_protocol::{AgentReply, AgentRequest};
use reply::ReplyKind;
pub(crate) use reply::tool_result;
use rmcp::handler::server::common::schema_for_type;
use rmcp::model::ToolAnnotations;
use serde_json::{Map, Value};
use std::fmt;
use tracing::warn;

/// What a tool tells an agent about its effects, as MCP's tool annotations.
/// A small local type: rmcp's builders are not `const`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Hints {
    /// The tool changes nothing.
    read_only: bool,
    /// The tool may destroy what exists: close it, or run what cannot be
    /// taken back. Meaningful only when it is not read-only.
    destructive: bool,
    /// Calling it again with the same arguments changes nothing more.
    /// Meaningful only when it is not read-only.
    idempotent: bool,
}

impl Hints {
    /// Reads and changes nothing.
    pub(crate) const READS: Hints = Hints {
        read_only: true,
        destructive: false,
        idempotent: true,
    };
    /// Changes something and destroys nothing; a second call changes more.
    pub(crate) const CHANGES: Hints = Hints {
        read_only: false,
        destructive: false,
        idempotent: false,
    };
    /// Sets something to what the arguments say and destroys nothing; a
    /// second call changes nothing more.
    pub(crate) const SETS: Hints = Hints {
        read_only: false,
        destructive: false,
        idempotent: true,
    };
    /// May destroy what exists, or do what cannot be taken back.
    pub(crate) const DESTROYS: Hints = Hints {
        read_only: false,
        destructive: true,
        idempotent: false,
    };

    fn annotations(self) -> ToolAnnotations {
        let annotations = ToolAnnotations::new().read_only(self.read_only);
        if self.read_only {
            return annotations;
        }
        annotations
            .destructive(self.destructive)
            .idempotent(self.idempotent)
    }
}

/// One tool an agent can call.
pub(crate) trait Tool {
    /// The tool's name, as the agent calls it.
    const NAME: &'static str;
    /// What the tool does, for the agent.
    const DESCRIPTION: &'static str;
    /// The tool's arguments. Doc comments on its fields become the schema's
    /// descriptions.
    type Params: serde::de::DeserializeOwned + rmcp::schemars::JsonSchema + 'static;

    /// The request the arguments ask for.
    fn request(params: Self::Params) -> Result<AgentRequest, InvalidParams>;

    /// The reply the server gives when the request succeeds. The JSON of
    /// each reply is shared, in `reply.rs`; any other reply is a tool error.
    const REPLY: ReplyKind = ReplyKind::Done;

    /// What the tool does to the multiplexer, for the agent to weigh before
    /// calling it. Each tool states its own where it is defined.
    const HINTS: Hints = Hints::CHANGES;

    /// Whether a call with arguments the tool cannot accept gets a tool
    /// error, as one the server refuses does, rather than a protocol error.
    const INVALID_IS_TOOL_ERROR: bool = false;
}

/// The arguments of a tool that takes none: any argument is refused.
#[derive(serde::Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct NoArguments {}

/// Arguments a tool cannot accept, and why.
#[derive(Debug)]
pub(crate) struct InvalidParams(pub(crate) String);

impl fmt::Display for InvalidParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A call ready to send: its request, and how to read the reply.
pub(crate) struct Prepared {
    /// The request to send to the server.
    pub(crate) request: AgentRequest,
    /// Turns the server's reply into the tool's result: the shared JSON of
    /// the reply the tool expects, or a tool error for any other.
    pub(crate) finish: fn(AgentReply) -> Result<Value, String>,
}

/// One registered tool: its listing, and how to prepare a call to it.
pub(crate) struct Route {
    /// The tool as `tools/list` shows it.
    pub(crate) tool: rmcp::model::Tool,
    /// The tool's [`Tool::INVALID_IS_TOOL_ERROR`].
    pub(crate) invalid_is_tool_error: bool,
    prepare: fn(Map<String, Value>) -> Result<Prepared, InvalidParams>,
}

impl Route {
    /// Checks a call's arguments and turns them into a request.
    pub(crate) fn prepare(&self, arguments: Map<String, Value>) -> Result<Prepared, InvalidParams> {
        (self.prepare)(arguments)
    }
}

fn route<T: Tool>() -> Route {
    Route {
        tool: rmcp::model::Tool::new(T::NAME, T::DESCRIPTION, schema_for_type::<T::Params>())
            .with_annotations(T::HINTS.annotations()),
        invalid_is_tool_error: T::INVALID_IS_TOOL_ERROR,
        prepare: prepare::<T>,
    }
}

fn prepare<T: Tool>(arguments: Map<String, Value>) -> Result<Prepared, InvalidParams> {
    let params = serde_json::from_value(Value::Object(arguments))
        .map_err(|error| InvalidParams(error.to_string()))?;
    Ok(Prepared {
        request: T::request(params)?,
        finish: finish::<T>,
    })
}

fn finish<T: Tool>(reply: AgentReply) -> Result<Value, String> {
    let kind = ReplyKind::of(&reply);
    if kind == T::REPLY {
        return Ok(reply::result(reply));
    }
    warn!(tool = T::NAME, expected = ?T::REPLY, got = ?kind, "unexpected reply from the server");
    Err(format!(
        "unexpected reply from the flummux server: {} expects {:?}, got {kind:?}",
        T::NAME,
        T::REPLY
    ))
}

/// Every tool the bridge offers.
pub(crate) fn routes() -> Vec<Route> {
    let mut routes = actions::routes();
    routes.extend(buffers::routes());
    routes.extend(input::routes());
    routes.extend(questions::routes());
    routes.extend(read::routes());
    routes
}

/// The kind of thing an id names, and so the sigil of its display form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IdKind {
    /// A pane, `%3`.
    Pane,
    /// A window, `@3`.
    Window,
    /// A session, `$3`.
    Session,
}

impl IdKind {
    const ALL: [IdKind; 3] = [IdKind::Pane, IdKind::Window, IdKind::Session];

    fn sigil(self) -> char {
        self.names().0
    }

    fn noun(self) -> &'static str {
        self.names().1
    }

    fn names(self) -> (char, &'static str) {
        match self {
            IdKind::Pane => ('%', "pane"),
            IdKind::Window => ('@', "window"),
            IdKind::Session => ('$', "session"),
        }
    }

    /// An id in display form.
    pub(crate) fn display(self, number: u32) -> String {
        format!("{}{number}", self.sigil())
    }

    /// Reads an id of this kind in display form.
    pub(crate) fn read(self, text: &str) -> Result<u32, InvalidParams> {
        let parsed = parse(text);
        if let Some((kind, number)) = parsed
            && kind == self
        {
            return Ok(number);
        }
        let noun = self.noun();
        let example = self.display(3);
        let found = parsed.map_or_else(
            || "not a".to_owned(),
            |(kind, _)| format!("a {} id, not a", kind.noun()),
        );
        Err(InvalidParams(format!(
            "{:?} is {found} {noun} id: name a {noun} like {example:?}",
            flummux_protocol::excerpt(text)
        )))
    }
}

/// Reads a sigil and then ASCII digits that fit a `u32`, and nothing else.
fn parse(text: &str) -> Option<(IdKind, u32)> {
    let kind = IdKind::ALL
        .into_iter()
        .find(|kind| text.starts_with(kind.sigil()))?;
    let digits = &text[kind.sigil().len_utf8()..];
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((kind, digits.parse().ok()?))
}

/// The helpers the tools' tests share.
#[cfg(test)]
pub(crate) mod test_support {
    use super::{InvalidParams, Prepared, Tool, route};
    use flummux_protocol::{AgentReply, AgentRequest};
    use serde_json::Value;

    /// Prepares a call to the tool `T`.
    pub(crate) fn prepare<T: Tool>(args: &Value) -> Result<Prepared, InvalidParams> {
        (route::<T>().prepare)(args.as_object().cloned().unwrap())
    }

    /// The schema of the arguments of the tool `T`, as `tools/list` gives it.
    pub(crate) fn schema<T: Tool>() -> Value {
        Value::Object((*route::<T>().tool.input_schema).clone())
    }

    /// Why the tool `T` refuses a call with `args`.
    pub(crate) fn refusal<T: Tool>(args: &Value) -> String {
        match prepare::<T>(args) {
            Err(InvalidParams(message)) => message,
            Ok(_) => panic!("{args} was accepted"),
        }
    }

    /// The request a valid call to the tool `T` makes.
    pub(crate) fn request<T: Tool>(args: &Value) -> AgentRequest {
        match prepare::<T>(args) {
            Ok(prepared) => prepared.request,
            Err(InvalidParams(message)) => panic!("{args} is invalid: {message}"),
        }
    }

    /// What a valid call to the tool `T` with `args` returns when the server
    /// answers `reply`.
    pub(crate) fn finished<T: Tool>(args: &Value, reply: AgentReply) -> Result<Value, String> {
        match prepare::<T>(args) {
            Ok(prepared) => (prepared.finish)(reply),
            Err(InvalidParams(message)) => panic!("{args} is invalid: {message}"),
        }
    }

    /// Checks that the tool `T` refuses each of `calls`.
    pub(crate) fn assert_invalid<T: Tool>(calls: &[Value]) {
        for args in calls {
            assert!(prepare::<T>(args).is_err(), "{args} was valid");
        }
    }

    /// A caller's text too long to quote whole: 31 `x`s after `start`.
    pub(crate) fn long_text(start: &str) -> String {
        format!("{start}{}", "x".repeat(100))
    }

    /// Checks that `error` quotes only the first 32 characters of `text`,
    /// marked as cut.
    pub(crate) fn assert_quoted_in_part(error: Result<impl Sized, InvalidParams>, text: &str) {
        let Err(InvalidParams(message)) = error else {
            panic!("{text:?} was accepted");
        };
        let start: String = text.chars().take(32).collect();
        assert!(message.contains(&format!("{start}…")), "{message}");
        assert!(!message.contains(text), "{message}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A tool that answers `PaneCreated`, to test what every tool shares.
    struct Probe;

    #[derive(serde::Deserialize, rmcp::schemars::JsonSchema)]
    #[schemars(crate = "rmcp::schemars")]
    struct NoParams {}

    impl Tool for Probe {
        const NAME: &'static str = "probe";
        const DESCRIPTION: &'static str = "A tool for tests.";
        const REPLY: ReplyKind = ReplyKind::PaneCreated;
        type Params = NoParams;

        fn request(_: NoParams) -> Result<AgentRequest, InvalidParams> {
            Ok(AgentRequest::ListSessions)
        }
    }

    #[test]
    fn display_ids_read_back_as_their_kind() {
        for kind in IdKind::ALL {
            for n in [0, 3, u32::MAX] {
                assert_eq!(kind.read(&kind.display(n)).ok(), Some(n));
            }
        }
        assert_eq!(IdKind::Window.display(2), "@2");
        assert_eq!(IdKind::Session.display(0), "$0");
    }

    #[test]
    fn anything_else_is_not_an_id() {
        for kind in IdKind::ALL {
            let sigil = kind.sigil();
            let texts = [
                "3".to_owned(),
                sigil.to_string(),
                format!("{sigil}-1"),
                format!("{sigil}+3"),
                format!("{sigil} 3"),
                format!("{sigil}3x"),
                format!("{sigil}4294967296"),
                String::new(),
                "é3".to_owned(),
            ];
            for text in texts {
                let Err(InvalidParams(message)) = kind.read(&text) else {
                    panic!("{text:?} parsed as a {}", kind.noun());
                };
                assert!(message.contains(&format!("{text:?}")), "{message}");
                assert!(
                    message.contains(&format!("{:?}", kind.display(3))),
                    "{message}"
                );
            }
        }
        assert!(IdKind::Pane.read("%٣").is_err());
    }

    #[test]
    fn a_long_id_is_quoted_in_part() {
        for start in ["%", "@1", "é"] {
            let text = test_support::long_text(start);
            test_support::assert_quoted_in_part(IdKind::Pane.read(&text), &text);
        }
    }

    #[test]
    fn an_id_of_another_kind_is_named() {
        let Err(InvalidParams(message)) = IdKind::Pane.read("@1") else {
            panic!("a window id read as a pane");
        };
        assert!(
            message.contains("is a window id, not a pane id"),
            "{message}"
        );
        assert!(message.contains("\"%3\""), "{message}");
        let Err(InvalidParams(message)) = IdKind::Session.read("%0") else {
            panic!("a pane id read as a session");
        };
        assert!(
            message.contains("is a pane id, not a session id"),
            "{message}"
        );
    }

    #[test]
    fn an_unexpected_reply_is_a_tool_error() {
        let Err(message) = finish::<Probe>(AgentReply::Done) else {
            panic!("a Done answered probe");
        };
        for part in ["probe", "PaneCreated", "Done"] {
            assert!(message.contains(part), "{message}");
        }
        assert_eq!(
            finish::<Probe>(AgentReply::PaneCreated { pane: 5 }),
            Ok(json!({"pane": "%5"}))
        );
    }

    #[test]
    fn tool_names_are_unique() {
        let routes = routes();
        let mut names: Vec<&str> = routes.iter().map(|r| &*r.tool.name).collect();
        assert!(names.contains(&"split-window"));
        let total = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), total);
    }

    #[test]
    fn hints_become_annotations() {
        let annotations = |hints: Hints| serde_json::to_value(hints.annotations()).unwrap();
        assert_eq!(annotations(Hints::READS), json!({"readOnlyHint": true}));
        assert_eq!(
            annotations(Hints::CHANGES),
            json!({"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false})
        );
        assert_eq!(
            annotations(Hints::SETS),
            json!({"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true})
        );
        assert_eq!(
            annotations(Hints::DESTROYS),
            json!({"readOnlyHint": false, "destructiveHint": true, "idempotentHint": false})
        );
    }

    #[test]
    fn every_tool_declares_what_it_does() {
        let table = [
            ("capture-pane", Hints::READS),
            ("wait-for-output", Hints::READS),
            ("list-sessions", Hints::READS),
            ("list-windows", Hints::READS),
            ("list-panes", Hints::READS),
            ("list-buffers", Hints::READS),
            ("break-pane", Hints::CHANGES),
            ("join-pane", Hints::CHANGES),
            ("resize-pane", Hints::CHANGES),
            ("zoom-pane", Hints::CHANGES),
            ("scroll-pane", Hints::CHANGES),
            ("display-message", Hints::CHANGES),
            ("select-pane", Hints::CHANGES),
            ("select-layout", Hints::CHANGES),
            ("swap-pane", Hints::CHANGES),
            ("rotate-window", Hints::CHANGES),
            ("highlight-pane", Hints::CHANGES),
            ("prompt-user", Hints::CHANGES),
            ("await-prompt", Hints::CHANGES),
            ("withdraw-prompt", Hints::CHANGES),
            ("select-window", Hints::SETS),
            ("rename-session", Hints::SETS),
            ("rename-window", Hints::SETS),
            ("source-file", Hints::SETS),
            ("new-session", Hints::DESTROYS),
            ("set-option", Hints::DESTROYS),
            ("new-window", Hints::DESTROYS),
            ("split-window", Hints::DESTROYS),
            ("send-keys", Hints::DESTROYS),
            ("kill-pane", Hints::DESTROYS),
            ("respawn-pane", Hints::DESTROYS),
            ("kill-window", Hints::DESTROYS),
            ("kill-session", Hints::DESTROYS),
            ("kill-server", Hints::DESTROYS),
            ("detach-client", Hints::DESTROYS),
            ("set-buffer", Hints::DESTROYS),
            ("paste-buffer", Hints::DESTROYS),
            ("delete-buffer", Hints::DESTROYS),
        ];
        let routes = routes();
        assert_eq!(routes.len(), table.len());
        for (name, hints) in table {
            let route = routes.iter().find(|route| route.tool.name == name);
            let annotations = route.and_then(|route| route.tool.annotations.as_ref());
            assert_eq!(annotations, Some(&hints.annotations()), "{name}");
        }
    }

    #[test]
    fn tools_that_take_nothing_make_their_request_and_refuse_any_argument() {
        let table = [
            ("list-sessions", AgentRequest::ListSessions),
            ("list-buffers", AgentRequest::ListBuffers),
            ("kill-server", AgentRequest::KillServer),
        ];
        let routes = routes();
        for (name, expected) in table {
            let route = routes.iter().find(|route| route.tool.name == name);
            let route = route.unwrap_or_else(|| panic!("no tool {name}"));
            let made = route.prepare(Map::new()).map(|prepared| prepared.request);
            assert_eq!(made.ok(), Some(expected), "{name}");
            let all = json!({"all": true})
                .as_object()
                .cloned()
                .unwrap_or_default();
            assert!(route.prepare(all).is_err(), "{name}");
        }
    }

    #[test]
    fn a_missing_target_is_said_the_same_way_everywhere() {
        let sentence = |noun: &str| match noun {
            "pane" => "A missing target is the pane this agent runs in, which this agent did not \
                create, so by default it is refused there: name a pane this agent created."
                .to_owned(),
            _ => format!(
                "A missing target is the {noun} holding the pane this agent runs in, and this \
                 agent did not create that pane, so by default it is refused there: name a \
                 {noun} whose panes this agent created."
            ),
        };
        let table = [
            ("capture-pane", "pane"),
            ("send-keys", "pane"),
            ("paste-buffer", "pane"),
            ("kill-pane", "pane"),
            ("respawn-pane", "pane"),
            ("highlight-pane", "pane"),
            ("resize-pane", "pane"),
            ("scroll-pane", "pane"),
            ("break-pane", "pane"),
            ("join-pane", "pane"),
            ("swap-pane", "pane"),
            ("select-layout", "window"),
            ("rotate-window", "window"),
            ("zoom-pane", "window"),
            ("kill-window", "window"),
            ("rename-window", "window"),
            ("kill-session", "session"),
            ("rename-session", "session"),
            ("set-option", "session"),
        ];
        let routes = routes();
        for (name, noun) in table {
            let route = routes.iter().find(|route| route.tool.name == name);
            let description = route.and_then(|route| route.tool.description.as_deref());
            let description = description.unwrap_or_default();
            assert!(
                description.contains(&sentence(noun)),
                "{name}: {description}"
            );
        }
    }
}
