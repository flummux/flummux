//! The agent tools: what each takes, the request it becomes, and what its
//! reply means to the agent.
//!
//! A tool is one file holding a [`Tool`] implementation. It never sees the
//! server's socket, the request ids or the MCP transport. Registering a tool
//! is one entry in the `routes` of its group (`actions`, `input` or `read`),
//! which [`routes`] joins.

#[macro_use]
mod actions;
mod input;
mod read;
mod reply;

use flummux_protocol::{AgentReply, AgentRequest};
use reply::ReplyKind;
pub(crate) use reply::tool_result;
use rmcp::handler::server::common::schema_for_type;
use serde_json::{Map, Value};
use std::fmt;
use tracing::warn;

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
    const REPLY: ReplyKind;
}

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
        tool: rmcp::model::Tool::new(T::NAME, T::DESCRIPTION, schema_for_type::<T::Params>()),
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
    routes.extend(input::routes());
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
        let example = self.display(3);
        let noun = self.noun();
        match parse(text) {
            Some((kind, number)) if kind == self => Ok(number),
            Some((kind, _)) => Err(InvalidParams(format!(
                "{text:?} is a {} id, not a {noun} id: name a {noun} like {example:?}",
                kind.noun()
            ))),
            None => Err(InvalidParams(format!(
                "{text:?} is not a {noun} id: name a {noun} like {example:?}"
            ))),
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::actions::split_window::SplitWindow;
    use serde_json::json;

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
        let Err(message) = finish::<SplitWindow>(AgentReply::Done) else {
            panic!("a Done answered split-window");
        };
        for part in ["split-window", "PaneCreated", "Done"] {
            assert!(message.contains(part), "{message}");
        }
        assert_eq!(
            finish::<SplitWindow>(AgentReply::PaneCreated { pane: 5 }),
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
}
