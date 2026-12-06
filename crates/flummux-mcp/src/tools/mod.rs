//! The agent tools: what each takes, the request it becomes, and what its
//! reply means to the agent.
//!
//! A tool is one file holding a [`Tool`] implementation. It never sees the
//! server's socket, the request ids or the MCP transport. Registering a tool
//! is one entry in [`routes`].

mod split_window;

use flummux_protocol::{AgentReply, AgentRequest};
use rmcp::handler::server::common::schema_for_type;
use serde_json::{Map, Value};
use std::fmt;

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

    /// What a successful reply means to the agent, or why it is an error.
    fn reply(reply: AgentReply) -> Result<Value, String>;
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
    /// Turns the server's reply into the tool's result.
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
        finish: T::reply,
    })
}

/// Every tool the bridge offers.
pub(crate) fn routes() -> Vec<Route> {
    vec![route::<split_window::SplitWindow>()]
}

/// Reads a pane id in display form (`%3`).
pub(crate) fn pane(text: &str) -> Result<u32, InvalidParams> {
    text.strip_prefix('%')
        .filter(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|digits| digits.parse().ok())
        .ok_or_else(|| {
            InvalidParams(format!(
                "{text:?} is not a pane id: name a pane like \"%3\""
            ))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pane_ids_in_display_form_parse() {
        assert_eq!(pane("%0").ok(), Some(0));
        assert_eq!(pane("%3").ok(), Some(3));
        assert_eq!(pane("%4294967295").ok(), Some(u32::MAX));
    }

    #[test]
    fn anything_else_is_not_a_pane() {
        for text in [
            "3",
            "%",
            "%-1",
            "%+3",
            "% 3",
            "%3x",
            "@1",
            "$0",
            "%4294967296",
            "",
        ] {
            let Err(InvalidParams(message)) = pane(text) else {
                panic!("{text:?} parsed as a pane");
            };
            assert!(message.contains(&format!("{text:?}")), "{message}");
            assert!(message.contains("%3"), "{message}");
        }
    }
}
