//! The JSON of every reply the server gives an agent, written once. Ids are
//! in display form (`%5`, `@2`, `$0`).

use crate::tools::IdKind;
use flummux_protocol::{
    AgentReply, BufferInfo, PaneInfo, PromptEnd, SessionInfo, WaitEnd, WindowInfo,
};
use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::{Value, json};

macro_rules! reply_kinds {
    ($($(#[$doc:meta])* $kind:ident),* $(,)?) => {
        /// Which of the server's replies a tool expects.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum ReplyKind {
            $($(#[$doc])* $kind),*
        }

        impl ReplyKind {
            /// The kind of a reply.
            pub(crate) fn of(reply: &AgentReply) -> ReplyKind {
                match reply {
                    $(AgentReply::$kind { .. } => ReplyKind::$kind),*
                }
            }
        }
    };
}

reply_kinds! {
    /// [`AgentReply::Done`].
    Done,
    /// [`AgentReply::PaneCreated`].
    PaneCreated,
    /// [`AgentReply::SessionCreated`].
    SessionCreated,
    /// [`AgentReply::WindowCreated`].
    WindowCreated,
    /// [`AgentReply::Captured`].
    Captured,
    /// [`AgentReply::Sessions`].
    Sessions,
    /// [`AgentReply::Windows`].
    Windows,
    /// [`AgentReply::Panes`].
    Panes,
    /// [`AgentReply::Waited`].
    Waited,
    /// [`AgentReply::BufferSet`].
    BufferSet,
    /// [`AgentReply::Buffers`].
    Buffers,
    /// [`AgentReply::Pasted`].
    Pasted,
    /// [`AgentReply::Typed`].
    Typed,
    /// [`AgentReply::Prompted`].
    Prompted,
}

/// What a tool returns when the request succeeded and has nothing to say.
fn done() -> Value {
    json!({})
}

/// The tool result for a reply. A capture is its text alone, not an object.
pub(crate) fn result(reply: AgentReply) -> Value {
    match reply {
        AgentReply::Done => done(),
        AgentReply::PaneCreated { pane } => json!({ "pane": IdKind::Pane.display(pane) }),
        AgentReply::SessionCreated {
            session,
            window,
            pane,
        } => json!({
            "session": IdKind::Session.display(session),
            "window": IdKind::Window.display(window),
            "pane": IdKind::Pane.display(pane),
        }),
        AgentReply::WindowCreated { window, pane } => json!({
            "window": IdKind::Window.display(window),
            "pane": IdKind::Pane.display(pane),
        }),
        AgentReply::Captured { text } => Value::String(text),
        AgentReply::Sessions { sessions } => {
            json!({ "sessions": sessions.iter().map(session_row).collect::<Vec<_>>() })
        }
        AgentReply::Windows { windows } => {
            json!({ "windows": windows.iter().map(window_row).collect::<Vec<_>>() })
        }
        AgentReply::Panes { panes } => {
            json!({ "panes": panes.iter().map(pane_row).collect::<Vec<_>>() })
        }
        AgentReply::Waited { ended, text, cut } => {
            json!({ "ended": wait_end(ended), "text": text, "cut": cut })
        }
        AgentReply::BufferSet { name, clipboard } => {
            json!({ "name": name, "clipboard": clipboard })
        }
        AgentReply::Buffers { buffers } => {
            json!({ "buffers": buffers.iter().map(buffer_row).collect::<Vec<_>>() })
        }
        AgentReply::Pasted { typed, output_at } => {
            json!({ "typed": typed, "output_at": output_at })
        }
        AgentReply::Typed { output_at } => json!({ "output_at": output_at }),
        AgentReply::Prompted { end } => prompt_end(end),
    }
}

fn wait_end(ended: WaitEnd) -> &'static str {
    match ended {
        WaitEnd::Pattern => "pattern",
        WaitEnd::Quiet => "quiet",
        WaitEnd::Exited => "exit",
        WaitEnd::Timeout => "timeout",
        WaitEnd::PaneClosed => "pane-closed",
    }
}

/// What an agent whose pane the person can see is told to do.
const PANE_VISIBLE: &str =
    "The person can see your pane: ask the question there, in your own session.";

/// How a question ended, with the answer if it was answered, or that it is
/// still open.
fn prompt_end(end: PromptEnd) -> Value {
    let reason = match end {
        PromptEnd::Answered { chosen, text } => {
            return json!({ "result": "answered", "chosen": chosen, "text": text });
        }
        PromptEnd::Pending => return json!({ "result": "pending" }),
        PromptEnd::PaneVisible => {
            return json!({
                "result": "unanswered",
                "reason": "pane-visible",
                "message": PANE_VISIBLE,
            });
        }
        PromptEnd::Dismissed => "dismissed",
        PromptEnd::Timeout => "timeout",
        PromptEnd::Withdrawn => "withdrawn",
        PromptEnd::ClientGone => "client-gone",
        PromptEnd::NoClient => "no-client",
        PromptEnd::CannotShow => "cannot-show",
        PromptEnd::TooMany => "too-many",
    };
    json!({ "result": "unanswered", "reason": reason })
}

/// What the agent gets back: the text itself for a string, so a capture is
/// read as a terminal shows it and is not sent twice; the JSON as structured
/// content for anything else.
pub(crate) fn tool_result(value: Value) -> CallToolResult {
    match value {
        Value::String(text) => CallToolResult::success(vec![ContentBlock::text(text)]),
        other => CallToolResult::structured(other),
    }
}

fn session_row(info: &SessionInfo) -> Value {
    json!({
        "session": IdKind::Session.display(info.id),
        "name": info.name,
        "windows": info.windows,
        "attached": info.attached,
    })
}

fn window_row(info: &WindowInfo) -> Value {
    json!({
        "window": IdKind::Window.display(info.id),
        "session": IdKind::Session.display(info.session),
        "index": info.index,
        "name": info.name,
        "active": info.active,
        "zoomed": info.zoomed,
        "panes": info.panes,
        "cols": info.size.cols,
        "rows": info.size.rows,
    })
}

fn pane_row(info: &PaneInfo) -> Value {
    json!({
        "pane": IdKind::Pane.display(info.id),
        "window": IdKind::Window.display(info.window),
        "session": IdKind::Session.display(info.session),
        "active": info.active,
        "cols": info.size.cols,
        "rows": info.size.rows,
        "title": info.title,
        "command": info.command,
        "pid": info.pid,
        "history": info.history,
        "agent": info.agent,
        "agent_label": info.agent_label,
        "dead": info.dead,
        "dead_status": info.dead_status,
        "dead_signal": info.dead_signal,
    })
}

fn buffer_row(info: &BufferInfo) -> Value {
    json!({
        "name": info.name,
        "bytes": info.bytes,
        "automatic": info.automatic,
        "agent": info.agent,
        "sample": info.sample,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use flummux_protocol::Size;

    fn size() -> Size {
        Size { cols: 80, rows: 24 }
    }

    #[test]
    fn a_questions_end_is_an_answer_or_a_reason() {
        let answered = PromptEnd::Answered {
            chosen: vec![0, 2],
            text: None,
        };
        let unanswered = |reason| json!({ "result": "unanswered", "reason": reason });
        let table = [
            (
                answered,
                json!({ "result": "answered", "chosen": [0, 2], "text": null }),
            ),
            (PromptEnd::Pending, json!({ "result": "pending" })),
            (PromptEnd::Dismissed, unanswered("dismissed")),
            (PromptEnd::Timeout, unanswered("timeout")),
            (PromptEnd::Withdrawn, unanswered("withdrawn")),
            (PromptEnd::ClientGone, unanswered("client-gone")),
            (PromptEnd::NoClient, unanswered("no-client")),
            (PromptEnd::CannotShow, unanswered("cannot-show")),
            (PromptEnd::TooMany, unanswered("too-many")),
            (
                PromptEnd::PaneVisible,
                json!({
                    "result": "unanswered",
                    "reason": "pane-visible",
                    "message": "The person can see your pane: ask the question there, in your own session.",
                }),
            ),
        ];
        for (end, expected) in table {
            assert_eq!(result(AgentReply::Prompted { end }), expected);
        }
    }

    fn pane_info(command: Option<&str>) -> PaneInfo {
        PaneInfo {
            id: 3,
            window: 1,
            session: 0,
            active: true,
            size: size(),
            title: if command.is_some() { "t" } else { "" }.to_owned(),
            command: command.map(str::to_owned),
            pid: command.map(|_| 300),
            history: 0,
            agent: command.map(|_| 7),
            agent_label: command.map(|_| "cc".to_owned()),
            dead: false,
            dead_status: None,
            dead_signal: None,
        }
    }

    #[test]
    fn every_reply_has_its_json() {
        let sessions = AgentReply::Sessions {
            sessions: vec![SessionInfo {
                id: 0,
                name: "w".to_owned(),
                windows: 1,
                attached: 2,
            }],
        };
        let windows = AgentReply::Windows {
            windows: vec![WindowInfo {
                id: 1,
                session: 0,
                index: 0,
                name: "sh".to_owned(),
                active: true,
                zoomed: false,
                panes: 2,
                size: size(),
            }],
        };
        let dead = PaneInfo {
            dead: true,
            dead_status: Some(3),
            ..pane_info(None)
        };
        let panes = AgentReply::Panes {
            panes: vec![pane_info(Some("vim")), dead],
        };
        let cases = [
            (AgentReply::Done, json!({})),
            (AgentReply::PaneCreated { pane: 5 }, json!({"pane": "%5"})),
            (
                AgentReply::SessionCreated {
                    session: 1,
                    window: 2,
                    pane: 3,
                },
                json!({"session": "$1", "window": "@2", "pane": "%3"}),
            ),
            (
                AgentReply::WindowCreated { window: 4, pane: 5 },
                json!({"window": "@4", "pane": "%5"}),
            ),
            (
                AgentReply::Captured {
                    text: "a\n".to_owned(),
                },
                Value::String("a\n".to_owned()),
            ),
            (
                sessions,
                json!({"sessions": [{"session": "$0", "name": "w", "windows": 1, "attached": 2}]}),
            ),
            (
                windows,
                json!({"windows": [{"window": "@1", "session": "$0", "index": 0, "name": "sh",
                    "active": true, "zoomed": false, "panes": 2, "cols": 80, "rows": 24}]}),
            ),
            (
                panes,
                json!({"panes": [
                    {"pane": "%3", "window": "@1", "session": "$0", "active": true, "cols": 80,
                     "rows": 24, "title": "t", "command": "vim", "pid": 300, "history": 0,
                     "agent": 7, "agent_label": "cc", "dead": false, "dead_status": null,
                     "dead_signal": null},
                    {"pane": "%3", "window": "@1", "session": "$0", "active": true, "cols": 80,
                     "rows": 24, "title": "", "command": null, "pid": null, "history": 0,
                     "agent": null, "agent_label": null, "dead": true, "dead_status": 3,
                     "dead_signal": null},
                ]}),
            ),
        ];
        for (reply, expected) in cases {
            assert_eq!(result(reply), expected);
        }
    }

    #[test]
    fn a_wait_names_how_it_ended() {
        for (ended, name) in [
            (WaitEnd::Pattern, "pattern"),
            (WaitEnd::Quiet, "quiet"),
            (WaitEnd::Exited, "exit"),
            (WaitEnd::Timeout, "timeout"),
            (WaitEnd::PaneClosed, "pane-closed"),
        ] {
            let reply = AgentReply::Waited {
                ended,
                text: "a\n".to_owned(),
                cut: true,
            };
            assert_eq!(
                result(reply),
                json!({"ended": name, "text": "a\n", "cut": true})
            );
        }
    }

    #[test]
    fn tool_result_is_text_for_a_capture_and_structured_otherwise() {
        let capture = tool_result(Value::String("a\nb\n".to_owned()));
        assert_eq!(capture.structured_content, None);
        assert_eq!(capture.content.len(), 1);
        assert_eq!(
            capture.content[0].as_text().map(|t| t.text.as_str()),
            Some("a\nb\n")
        );
        let value = json!({"pane": "%5"});
        assert_eq!(tool_result(value.clone()).structured_content, Some(value));
    }

    #[test]
    fn reply_kind_names_each_reply() {
        let cases = [
            (AgentReply::Done, ReplyKind::Done),
            (AgentReply::PaneCreated { pane: 1 }, ReplyKind::PaneCreated),
            (
                AgentReply::SessionCreated {
                    session: 1,
                    window: 2,
                    pane: 3,
                },
                ReplyKind::SessionCreated,
            ),
            (
                AgentReply::WindowCreated { window: 1, pane: 2 },
                ReplyKind::WindowCreated,
            ),
            (
                AgentReply::Captured {
                    text: String::new(),
                },
                ReplyKind::Captured,
            ),
            (
                AgentReply::Sessions { sessions: vec![] },
                ReplyKind::Sessions,
            ),
            (AgentReply::Windows { windows: vec![] }, ReplyKind::Windows),
            (AgentReply::Panes { panes: vec![] }, ReplyKind::Panes),
            (
                AgentReply::BufferSet {
                    name: None,
                    clipboard: false,
                },
                ReplyKind::BufferSet,
            ),
            (AgentReply::Buffers { buffers: vec![] }, ReplyKind::Buffers),
            (
                AgentReply::Pasted {
                    typed: true,
                    output_at: None,
                },
                ReplyKind::Pasted,
            ),
            (AgentReply::Typed { output_at: None }, ReplyKind::Typed),
            (
                AgentReply::Prompted {
                    end: PromptEnd::Dismissed,
                },
                ReplyKind::Prompted,
            ),
            (
                AgentReply::Waited {
                    ended: WaitEnd::Timeout,
                    text: String::new(),
                    cut: false,
                },
                ReplyKind::Waited,
            ),
        ];
        for (reply, kind) in cases {
            assert_eq!(ReplyKind::of(&reply), kind);
        }
    }
}
