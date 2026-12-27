//! `list-sessions`: lists every session.

use crate::tools::{Hints, NoArguments, ReplyKind};
use flummux_protocol::AgentRequest;

params_tool!(
    ListSessions,
    "list-sessions",
    NoArguments,
    "Lists every flummux session. Returns {\"sessions\": [...]}, one row per session with its \
        id (\"session\", like \"$0\"), \"name\", number of \"windows\" and number of \
        \"attached\" clients. Allowed by default. It shows every session, including a person's, at \
        most 4096 rows.",
    reply: ReplyKind::Sessions,
    hints: Hints::READS,
    |_params| Ok(AgentRequest::ListSessions)
);
