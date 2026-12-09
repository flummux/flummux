//! `list-sessions`: lists every session.

argless_tool!(
    ListSessions,
    "list-sessions",
    "Lists every flummux session. Returns {\"sessions\": [...]}, one row per session with its \
        id (\"session\", like \"$0\"), \"name\", number of \"windows\" and number of \
        \"attached\" clients. Allowed by default. It shows every session, including a person's, at \
        most 4096 rows.",
    reply: Sessions,
    hints: READS,
    request: flummux_protocol::AgentRequest::ListSessions,
);
