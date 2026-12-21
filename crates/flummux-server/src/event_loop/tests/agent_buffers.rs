//! The paste buffer requests an agent sends, mapped in `agent/buffers.rs`,
//! through the wire path: an `AgentRequest` from an agent connection,
//! answered by the state.

use flummux_protocol::{AgentReply, AgentRequest, BufferInfo};

use super::agent::split;
use super::wire::Wire;
use super::*;

/// How an agent is refused setting the host clipboard by default.
const CLIPBOARD_DENIED: &str = "client.clipboard denied: agents may not set the system clipboard unless allowed in [agents] allow";
/// How an agent is refused reading a person's paste buffer by default.
const READ_DENIED: &str = "buffer.read denied: agents may not read a paste buffer they did not write unless allowed in [agents] allow";

/// A state under `[agents]` lines `agents`: client 1 made session `w`
/// (`%0`, a person's pane) and, when `attached`, is attached to it; client 2
/// is agent 0, started in no pane, which split `%0` into its own `%1`.
struct Clerk {
    wire: Wire,
    /// The id of the agent's next request.
    next_id: u64,
}

impl Clerk {
    fn new(agents: &str, attached: bool) -> Clerk {
        let mut wire = Wire::with_agents(agents, INPUT_BACKLOG, 2);
        wire.request(1, new_session(attached));
        wire.hello(2, None);
        wire.request(2, split(1, Some(0), false));
        wire.state.start_queued_panes();
        wire.state.render_dirty();
        wire.queued(1);
        wire.queued(2);
        Clerk { wire, next_id: 2 }
    }

    /// Sends `request` as the agent's next request and returns the result
    /// of its reply.
    fn ask(&mut self, request: AgentRequest) -> Result<AgentReply, String> {
        let id = self.next_id;
        self.next_id += 1;
        self.wire.ask(2, id, request)
    }

    /// Has the agent write `text` to the buffer `name`.
    fn set(
        &mut self,
        name: Option<&str>,
        text: &str,
        clipboard: bool,
    ) -> Result<AgentReply, String> {
        self.ask(AgentRequest::SetBuffer {
            name: name.map(str::to_owned),
            text: text.to_owned(),
            append: false,
            clipboard,
        })
    }

    /// What has been typed into `%pane` since the last look.
    fn typed(&self, pane: u32) -> Vec<u8> {
        let mut receivers = self.wire.receivers.lock().unwrap();
        let writer = receivers.get_mut(&PaneId(pane)).expect("the pane started");
        writer.take_written()
    }

    /// The texts of the clipboards queued for client 1 since the last look.
    fn clipboards(&mut self) -> Vec<String> {
        self.wire
            .queued(1)
            .into_iter()
            .filter_map(|msg| match msg {
                ServerMessage::SetClipboard { text } => Some(text),
                _ => None,
            })
            .collect()
    }
}

/// The reply to a buffer written as `name`, sent to a clipboard when
/// `clipboard`.
fn written(name: &str, clipboard: bool) -> AgentReply {
    AgentReply::BufferSet {
        name: Some(name.to_owned()),
        clipboard,
    }
}

/// A paste of the buffer `name` into `pane`, bracketed if the program asks.
fn paste(pane: Option<u32>, name: &str) -> AgentRequest {
    AgentRequest::PasteBuffer {
        pane,
        name: Some(name.to_owned()),
        delete: false,
        bracket: true,
        separator: None,
    }
}

#[test]
fn agent_sets_and_pastes_a_named_buffer_into_its_pane() {
    let mut c = Clerk::new("", false);
    c.typed(1);
    assert_eq!(
        c.set(Some("mine"), "echo hi\n", false),
        Ok(written("mine", false))
    );
    let typed = Ok(AgentReply::Pasted {
        typed: true,
        output_at: Some(0),
    });
    assert_eq!(c.ask(paste(Some(1), "mine")), typed);
    assert_eq!(c.typed(1), b"echo hi\r");
    let separated = AgentRequest::PasteBuffer {
        pane: Some(1),
        name: Some("mine".into()),
        delete: true,
        bracket: false,
        separator: Some(";".into()),
    };
    assert_eq!(c.ask(separated), typed);
    assert_eq!(c.typed(1), b"echo hi;");
    let probe = Err(READ_DENIED.to_owned());
    assert_eq!(c.ask(paste(Some(1), "mine")), probe);
}

#[test]
fn a_paste_returns_a_cursor_only_where_the_agent_may_read_the_pane() {
    let rows = [
        ("", 1, Some(0)),
        ("deny = [\"pane.read\"]", 1, None),
        ("request = [\"pane.read\"]", 1, None),
        ("input = \"any\"", 0, None),
        ("input = \"any\"\nallow = [\"pane.read\"]", 0, Some(0)),
    ];
    for (agents, pane, output_at) in rows {
        let mut c = Clerk::new(agents, false);
        c.typed(pane);
        let nothing = AgentRequest::PasteBuffer {
            pane: Some(pane),
            name: None,
            delete: false,
            bracket: true,
            separator: None,
        };
        assert_eq!(
            c.ask(nothing),
            Ok(AgentReply::Pasted {
                typed: false,
                output_at,
            }),
            "{agents}"
        );
        assert_eq!(c.typed(pane), b"", "{agents}");
        assert_eq!(
            c.set(Some("mine"), "echo hi\n", false),
            Ok(written("mine", false)),
            "{agents}"
        );
        assert_eq!(
            c.ask(paste(Some(pane), "mine")),
            Ok(AgentReply::Pasted {
                typed: true,
                output_at,
            }),
            "{agents}"
        );
        assert_eq!(c.typed(pane), b"echo hi\r", "{agents}");
    }
}

#[test]
fn agent_list_shows_hidden_characters_as_replacement() {
    let mut c = Clerk::new("", false);
    assert_eq!(
        c.set(Some("x"), "a\u{202e}b", false),
        Ok(written("x", false))
    );
    let row = BufferInfo {
        name: "x".into(),
        bytes: 5,
        automatic: false,
        agent: Some(0),
        sample: "a\u{FFFD}b".into(),
    };
    let listed = Ok(AgentReply::Buffers { buffers: vec![row] });
    assert_eq!(c.ask(AgentRequest::ListBuffers), listed);
    assert_eq!(
        c.ask(AgentRequest::RenameBuffer {
            name: Some("x".into()),
            new_name: "y".into(),
        }),
        Ok(written("y", false))
    );
    let delete = AgentRequest::DeleteBuffer {
        name: Some("y".into()),
    };
    assert_eq!(c.ask(delete), Ok(AgentReply::Done));
    let none = Ok(AgentReply::Buffers { buffers: vec![] });
    assert_eq!(c.ask(AgentRequest::ListBuffers), none);
}

#[test]
fn agent_may_not_read_a_persons_buffer_by_default() {
    let mut c = Clerk::new("", false);
    assert_eq!(c.wire.command_line(1, &["set-buffer", "secret"]), "");
    let denied = Err(READ_DENIED.to_owned());
    assert_eq!(c.ask(AgentRequest::ListBuffers), denied);
    assert_eq!(c.ask(paste(Some(1), "buffer0")), denied);
    assert_eq!(c.typed(1), b"");
}

#[test]
fn agent_clipboard_without_a_client_is_an_error() {
    let mut c = Clerk::new("allow = [\"client.clipboard\"]", false);
    let none = Err("no client attached".to_owned());
    assert_eq!(c.set(Some("n"), "x", true), none);
    assert_eq!(c.wire.command_line(1, &["list-buffers"]), "");
}

#[test]
fn agent_clipboard_needs_allow_and_reaches_the_attached_client() {
    let mut c = Clerk::new("", true);
    assert_eq!(
        c.set(Some("n"), "x", true),
        Err(CLIPBOARD_DENIED.to_owned())
    );
    assert_eq!(c.clipboards(), [] as [&str; 0]);

    let mut c = Clerk::new("allow = [\"client.clipboard\"]", true);
    assert_eq!(c.set(Some("n"), "x", true), Ok(written("n", true)));
    assert_eq!(c.clipboards(), ["x"]);
}

#[test]
fn agent_paste_without_a_pane_needs_an_origin() {
    let mut c = Clerk::new("", false);
    c.set(Some("n"), "x", false).unwrap();
    let no_origin = Err("no target pane: this agent was not started inside a pane".to_owned());
    assert_eq!(c.ask(paste(None, "n")), no_origin);
}

#[test]
fn list_buffers_is_answered_in_turn() {
    assert!(outbox::is_answered_agent_request(
        &AgentRequest::ListBuffers
    ));
    let changes = [
        AgentRequest::SetBuffer {
            name: None,
            text: "x".into(),
            append: false,
            clipboard: false,
        },
        AgentRequest::RenameBuffer {
            name: None,
            new_name: "n".into(),
        },
        paste(None, "n"),
        AgentRequest::DeleteBuffer { name: None },
    ];
    for request in changes {
        assert!(!outbox::is_answered_agent_request(&request), "{request:?}");
    }
}
