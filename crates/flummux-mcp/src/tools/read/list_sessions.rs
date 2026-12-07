//! `list-sessions`: lists every session.

use crate::tools::{Hints, InvalidParams, ReplyKind, Tool};
use flummux_protocol::AgentRequest;
use rmcp::schemars::JsonSchema;
use serde::Deserialize;

/// The `list-sessions` tool.
pub(crate) struct ListSessions;

/// `list-sessions` takes no arguments.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {}

impl Tool for ListSessions {
    const NAME: &'static str = "list-sessions";
    const DESCRIPTION: &'static str = "Lists every flummux session. Returns {\"sessions\": [...]}, \
        one row per session with its id (\"session\", like \"$0\"), \"name\", number of \
        \"windows\" and number of \"attached\" clients. Allowed by default. It shows every \
        session, including a person's, at most 4096 rows.";
    const REPLY: ReplyKind = ReplyKind::Sessions;
    const HINTS: Hints = Hints::READS;
    type Params = Params;

    fn request(_: Params) -> Result<AgentRequest, InvalidParams> {
        Ok(AgentRequest::ListSessions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::test_support::{prepare, request};
    use serde_json::json;

    #[test]
    fn it_lists_every_session() {
        assert_eq!(
            request::<ListSessions>(&json!({})),
            AgentRequest::ListSessions
        );
    }

    #[test]
    fn it_takes_no_arguments() {
        assert!(prepare::<ListSessions>(&json!({"all": true})).is_err());
    }
}
