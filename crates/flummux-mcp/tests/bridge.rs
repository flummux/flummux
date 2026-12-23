//! The bridge between an MCP client and a scripted flummux server.
#![cfg(test)]

use flummux_mcp::{BridgeError, Options, serve};
use flummux_protocol::{
    AgentReply, AgentRequest, ClientMessage, CodecError, MAX_MESSAGE_LEN, ServerMessage, SplitAxis,
    read_message, write_message,
};
use rmcp::model::{
    CallToolRequestParams, CallToolResult, ClientCapabilities, ClientConfig, ErrorCode,
    Implementation,
};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceError, ServiceExt};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, duplex};
use tokio::task::JoinHandle;
use tokio::time::timeout;

/// Only guards against a hang; no test waits on it to make progress.
const GUARD: Duration = Duration::from_secs(60);

/// What a call in flight gets when the server's stream ends or fails.
const UNANSWERED: &str =
    "the flummux server went away before answering: the call may or may not have taken effect";

/// The flummux server's side of the bridge's socket.
struct Peer(DuplexStream);

impl Peer {
    async fn recv(&mut self) -> ClientMessage {
        timeout(GUARD, read_message(&mut self.0))
            .await
            .expect("the bridge sent nothing")
            .unwrap()
            .expect("the bridge closed the server stream")
    }

    async fn send(&mut self, message: ServerMessage) {
        write_message(&mut self.0, &message).await.unwrap();
    }

    async fn expect_hello(&mut self) -> ClientMessage {
        let hello = self.recv().await;
        assert!(
            matches!(hello, ClientMessage::AgentHello { .. }),
            "{hello:?}"
        );
        hello
    }

    async fn expect_request(&mut self) -> (u64, AgentRequest) {
        match self.recv().await {
            ClientMessage::AgentRequest { id, request } => (id, request),
            other => panic!("expected an agent request, got {other:?}"),
        }
    }

    async fn reply(&mut self, id: u64, result: Result<AgentReply, String>) {
        self.send(ServerMessage::AgentReply { id, result }).await;
    }

    /// Reads the hello and one request, and answers it with `pane`.
    async fn answer_first(&mut self, pane: u32) {
        self.expect_hello().await;
        self.answer_next(pane).await;
    }

    /// Reads one request and answers it with `pane`.
    async fn answer_next(&mut self, pane: u32) {
        let (id, _) = self.expect_request().await;
        self.reply(id, Ok(AgentReply::PaneCreated { pane })).await;
    }
}

/// The agent host's side: an `rmcp` client.
struct Agent(RunningService<RoleClient, ClientConfig>);

impl Agent {
    async fn call(&self, tool: &str, args: Value) -> Result<CallToolResult, ServiceError> {
        let params = CallToolRequestParams::new(tool.to_owned())
            .with_arguments(args.as_object().cloned().unwrap());
        timeout(GUARD, self.0.call_tool(params))
            .await
            .expect("the call hung")
    }

    async fn split(&self, args: Value) -> CallToolResult {
        self.call("split-window", args).await.unwrap()
    }
}

struct Rig {
    client: Agent,
    peer: Peer,
    bridge: JoinHandle<Result<(), BridgeError>>,
}

/// Starts the bridge; returns the peer's end of the server stream and the
/// MCP client's end.
fn spawn_bridge(
    origin_pane: Option<u32>,
) -> (Peer, DuplexStream, JoinHandle<Result<(), BridgeError>>) {
    let (peer_end, server_end) = duplex(64 * 1024);
    let (client_end, bridge_end) = duplex(64 * 1024);
    let (read, write) = tokio::io::split(bridge_end);
    let bridge = tokio::spawn(serve(server_end, read, write, Options { origin_pane }));
    (Peer(peer_end), client_end, bridge)
}

async fn start(origin_pane: Option<u32>) -> Rig {
    let (peer, client_end, bridge) = spawn_bridge(origin_pane);
    let info = ClientConfig::new(
        ClientCapabilities::default(),
        Implementation::new("test-agent", "1"),
    );
    let client = timeout(GUARD, info.serve(client_end))
        .await
        .expect("initialisation hung")
        .unwrap();
    Rig {
        client: Agent(client),
        peer,
        bridge,
    }
}

async fn ended(bridge: JoinHandle<Result<(), BridgeError>>) -> Result<(), BridgeError> {
    timeout(GUARD, bridge)
        .await
        .expect("the bridge did not end")
        .unwrap()
}

/// The text of a result's one content block.
fn text(result: &CallToolResult) -> &str {
    let [block] = result.content.as_slice() else {
        panic!("expected one content block: {result:?}");
    };
    &block.as_text().expect("a text block").text
}

fn assert_tool_error(result: &CallToolResult, message: &str) {
    assert_eq!(result.is_error, Some(true), "{result:?}");
    assert_eq!(text(result), message);
}

fn assert_pane(result: &CallToolResult, pane: &str) {
    let expected = json!({ "pane": pane });
    assert_ne!(result.is_error, Some(true), "{result:?}");
    assert_eq!(result.structured_content, Some(expected.clone()));
    assert_eq!(
        serde_json::from_str::<Value>(text(result)).unwrap(),
        expected
    );
}

#[tokio::test]
async fn tools_list_shows_every_tool_with_its_schema() {
    let rig = start(None).await;
    let tools = rig.client.0.list_all_tools().await.unwrap();
    for name in [
        "split-window",
        "new-session",
        "kill-server",
        "capture-pane",
        "list-panes",
        "wait-for-output",
    ] {
        assert!(
            tools.iter().any(|tool| tool.name == name),
            "{name}: {tools:?}"
        );
    }
    for tool in &tools {
        assert_ne!(tool.description.as_deref().unwrap_or_default(), "");
        assert_eq!(tool.input_schema["type"], "object", "{tool:?}");
    }
}

#[tokio::test]
async fn kill_server_is_done_then_the_bridge_ends() {
    let Rig {
        client,
        mut peer,
        bridge,
    } = start(None).await;
    let peer = async move {
        peer.expect_hello().await;
        let (id, request) = peer.expect_request().await;
        assert_eq!(request, AgentRequest::KillServer);
        peer.reply(id, Ok(AgentReply::Done)).await;
        drop(peer);
    };
    let (result, ()) = tokio::join!(client.call("kill-server", json!({})), peer);
    let result = result.unwrap();
    assert_ne!(result.is_error, Some(true), "{result:?}");
    assert_eq!(result.structured_content, Some(json!({})));
    assert!(matches!(
        ended(bridge).await,
        Err(BridgeError::ServerClosed)
    ));
}

#[tokio::test]
async fn the_hello_comes_once_before_the_first_request() {
    let mut rig = start(Some(3)).await;
    let peer = async {
        assert_eq!(
            rig.peer.recv().await,
            ClientMessage::AgentHello {
                origin_pane: Some(3),
                name: Some("test-agent".to_owned()),
            }
        );
        let (id, request) = rig.peer.expect_request().await;
        assert_eq!(
            request,
            AgentRequest::SplitPane {
                pane: None,
                axis: SplitAxis::TopBottom,
                command: None,
                cwd: None,
                focus: false,
            }
        );
        rig.peer
            .reply(id, Ok(AgentReply::PaneCreated { pane: 7 }))
            .await;
        id
    };
    let (result, first) = tokio::join!(rig.client.split(json!({})), peer);
    assert_pane(&result, "%7");

    let peer = async {
        let (id, _) = rig.peer.expect_request().await;
        rig.peer
            .reply(id, Ok(AgentReply::PaneCreated { pane: 8 }))
            .await;
        id
    };
    let (result, second) = tokio::join!(rig.client.split(json!({})), peer);
    assert_pane(&result, "%8");
    assert_ne!(second, first);
}

/// Sends a bridge, as its host's first message, a `split-window` call of MCP
/// protocol 2026-07-28, which has no `initialize`: the call's own metadata
/// carries `client_info`, if there is one. Returns the name in the hello the
/// server gets, once the call has succeeded.
async fn name_without_initialize(client_info: Option<Value>) -> Option<String> {
    let (mut peer, mut host, _bridge) = spawn_bridge(None);
    let mut meta = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
    });
    if let Some(info) = client_info {
        meta["io.modelcontextprotocol/clientInfo"] = info;
    }
    let call = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": "split-window", "arguments": {}, "_meta": meta },
    });
    host.write_all(format!("{call}\n").as_bytes())
        .await
        .unwrap();
    let hello = peer.expect_hello().await;
    peer.answer_next(7).await;

    let mut line = String::new();
    timeout(GUARD, BufReader::new(host).read_line(&mut line))
        .await
        .expect("the bridge did not answer")
        .unwrap();
    let response: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(
        response["result"]["structuredContent"],
        json!({ "pane": "%7" }),
        "{response}"
    );
    let ClientMessage::AgentHello { name, .. } = hello else {
        panic!("expected a hello, got {hello:?}");
    };
    name
}

#[tokio::test]
async fn a_client_that_sends_no_initialize_is_named_by_its_calls_metadata() {
    let info = json!({ "name": "modern-agent", "version": "1" });
    assert_eq!(
        name_without_initialize(Some(info)).await.as_deref(),
        Some("modern-agent")
    );
}

#[tokio::test]
async fn a_client_that_sends_no_initialize_and_no_usable_name_still_calls() {
    for info in [None, Some(json!("not an implementation"))] {
        assert_eq!(name_without_initialize(info).await, None);
    }
}

#[tokio::test]
async fn an_err_reply_is_a_tool_error_with_the_servers_text() {
    let denial = "pane.split denied: agents may only split panes they created";
    let mut rig = start(None).await;
    let peer = async {
        rig.peer.expect_hello().await;
        let (id, _) = rig.peer.expect_request().await;
        rig.peer.reply(id, Err(denial.to_owned())).await;
    };
    let (result, ()) = tokio::join!(rig.client.split(json!({"target": "%1"})), peer);
    assert_tool_error(&result, denial);

    let (result, ()) = tokio::join!(rig.client.split(json!({})), rig.peer.answer_next(2));
    assert_pane(&result, "%2");
    assert!(!rig.bridge.is_finished());
}

#[tokio::test]
async fn an_oversized_call_is_a_tool_error_and_the_bridge_goes_on() {
    let mut rig = start(None).await;
    let (result, ()) = tokio::join!(rig.client.split(json!({})), rig.peer.answer_first(1));
    assert_pane(&result, "%1");

    let text = "x".repeat(20 * 1024 * 1024);
    let args = json!({ "name": "big", "text": text });
    let refused = rig.client.call("set-buffer", args).await.unwrap();
    assert_tool_error(
        &refused,
        "the request is too large and was not sent: 20971534 bytes, at most 16777216",
    );

    let (result, ()) = tokio::join!(rig.client.split(json!({})), rig.peer.answer_next(2));
    assert_pane(&result, "%2");
}

#[tokio::test]
async fn escaped_text_that_fits_a_message_reaches_the_server() {
    let mut rig = start(None).await;
    // Two bytes of JSON for each byte of text.
    let text = "\n".repeat(MAX_MESSAGE_LEN as usize / 2 + 1);
    let args = json!({ "target": "%1", "keys": [{ "text": text }] });
    let peer = async {
        rig.peer.expect_hello().await;
        let (id, request) = rig.peer.expect_request().await;
        assert!(
            matches!(request, AgentRequest::SendKeys { .. }),
            "not send-keys"
        );
        rig.peer.reply(id, Err("busy".to_owned())).await;
    };
    let (result, ()) = tokio::join!(rig.client.call("send-keys", args), peer);
    assert_tool_error(&result.unwrap(), "busy");
}

#[tokio::test]
async fn overlapping_calls_get_their_own_replies() {
    let mut rig = start(None).await;
    let peer = async {
        let mut messages = Vec::new();
        for _ in 0..3 {
            messages.push(rig.peer.recv().await);
        }
        let hellos = messages
            .iter()
            .filter(|message| matches!(message, ClientMessage::AgentHello { .. }))
            .count();
        assert_eq!(hellos, 1, "{messages:?}");
        assert!(
            matches!(messages[0], ClientMessage::AgentHello { .. }),
            "{messages:?}"
        );
        for message in messages.into_iter().skip(1).rev() {
            let ClientMessage::AgentRequest {
                id,
                request:
                    AgentRequest::SplitPane {
                        pane: Some(target), ..
                    },
            } = message
            else {
                panic!("expected a split with a target, got {message:?}");
            };
            rig.peer
                .reply(id, Ok(AgentReply::PaneCreated { pane: 10 + target }))
                .await;
        }
    };
    let (first, second, ()) = tokio::join!(
        rig.client.split(json!({"target": "%1"})),
        rig.client.split(json!({"target": "%2"})),
        peer,
    );
    assert_pane(&first, "%11");
    assert_pane(&second, "%12");
}

#[tokio::test]
async fn invalid_parameters_are_an_error_and_send_nothing() {
    let mut rig = start(None).await;
    for (tool, args) in [
        ("split-window", json!({"target": "@1"})),
        ("no-such-tool", json!({})),
    ] {
        match rig.client.call(tool, args).await {
            Err(ServiceError::McpError(error)) => {
                assert_eq!(error.code, ErrorCode::INVALID_PARAMS, "{error:?}");
            }
            other => panic!("{tool}: expected invalid params, got {other:?}"),
        }
    }
    let untimely = json!({"id": "q", "text": "t", "timeout": 0});
    let refused = rig.client.call("prompt-user", untimely).await.unwrap();
    assert_tool_error(&refused, "timeout must be between 1 and 86400 seconds");
    for (tool, unknown_field) in [
        ("prompt-user", json!({"id": "q", "text": "t", "all": true})),
        ("await-prompt", json!({"id": "q", "wait": 1, "all": true})),
        ("withdraw-prompt", json!({"id": "q", "all": true})),
    ] {
        let refused = rig.client.call(tool, unknown_field).await;
        assert_eq!(refused.unwrap().is_error, Some(true), "{tool}");
    }
    let (result, ()) = tokio::join!(rig.client.split(json!({})), rig.peer.answer_first(1));
    assert_pane(&result, "%1");
}

#[tokio::test]
async fn an_unknown_tool_is_named_in_part() {
    let rig = start(None).await;
    let name = format!("no-such-tool-{}", "x".repeat(100));
    match rig.client.call(&name, json!({})).await {
        Err(ServiceError::McpError(error)) => {
            assert!(
                error.message.contains(&format!("{}…", &name[..32])),
                "{error:?}"
            );
            assert!(!error.message.contains(&name), "{error:?}");
        }
        other => panic!("expected invalid params, got {other:?}"),
    }
}

#[tokio::test]
async fn unknown_ids_and_stray_messages_are_ignored() {
    let mut rig = start(None).await;
    let peer = async {
        rig.peer.expect_hello().await;
        let (id, _) = rig.peer.expect_request().await;
        for message in [
            ServerMessage::AgentWelcome { agent: 1 },
            ServerMessage::AgentReply {
                id: id + 1000,
                result: Ok(AgentReply::PaneCreated { pane: 99 }),
            },
            ServerMessage::SessionCreated {
                name: "s".to_owned(),
                output: String::new(),
            },
            ServerMessage::Error {
                message: "stray".to_owned(),
            },
        ] {
            rig.peer.send(message).await;
        }
        rig.peer
            .reply(id, Ok(AgentReply::PaneCreated { pane: 4 }))
            .await;
    };
    let (result, ()) = tokio::join!(rig.client.split(json!({})), peer);
    assert_pane(&result, "%4");

    let (result, ()) = tokio::join!(rig.client.split(json!({})), rig.peer.answer_next(5));
    assert_pane(&result, "%5");
}

#[tokio::test]
async fn the_server_going_away_mid_call_leaves_its_outcome_unknown_and_ends_the_bridge() {
    let Rig {
        client,
        mut peer,
        bridge,
    } = start(None).await;
    let peer = async move {
        peer.expect_hello().await;
        peer.expect_request().await;
        drop(peer);
    };
    let (result, ()) = tokio::join!(client.split(json!({})), peer);
    assert_tool_error(&result, UNANSWERED);
    assert!(matches!(
        ended(bridge).await,
        Err(BridgeError::ServerClosed)
    ));
}

#[tokio::test]
async fn garbage_from_the_server_ends_the_bridge_with_its_cause() {
    let mut rig = start(None).await;
    let peer = async {
        rig.peer.expect_hello().await;
        rig.peer.expect_request().await;
        rig.peer
            .0
            .write_all(&[0, 0, 0, 3, 0xff, 0xff, 0xff])
            .await
            .unwrap();
    };
    let (result, ()) = tokio::join!(rig.client.split(json!({})), peer);
    assert_tool_error(&result, UNANSWERED);
    let outcome = ended(rig.bridge).await;
    assert!(
        matches!(
            outcome,
            Err(BridgeError::ServerFailed(CodecError::Decode(_)))
        ),
        "{outcome:?}"
    );
}

#[tokio::test]
async fn a_server_gone_before_initialisation_ends_the_bridge() {
    let (peer, _client_end, bridge) = spawn_bridge(None);
    drop(peer);
    assert!(matches!(
        ended(bridge).await,
        Err(BridgeError::ServerClosed)
    ));
}

#[tokio::test]
async fn a_refused_hello_fails_the_call_with_the_servers_text() {
    let refusal = "agents are not supported by this server yet";
    let mut rig = start(None).await;
    let peer = async {
        rig.peer.expect_hello().await;
        rig.peer.expect_request().await;
        rig.peer
            .send(ServerMessage::Error {
                message: refusal.to_owned(),
            })
            .await;
    };
    let (result, ()) = tokio::join!(rig.client.split(json!({})), peer);
    assert_tool_error(&result, refusal);
    match ended(rig.bridge).await {
        Err(BridgeError::Refused(text)) => assert_eq!(text, refusal),
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[tokio::test]
async fn mcp_input_ending_returns_ok() {
    let rig = start(None).await;
    rig.client.0.list_all_tools().await.unwrap();
    rig.client.0.cancel().await.unwrap();
    assert!(ended(rig.bridge).await.is_ok());
}

#[tokio::test]
async fn mcp_input_ending_before_initialisation_returns_ok() {
    let (_peer, client_end, bridge) = spawn_bridge(None);
    drop(client_end);
    assert!(ended(bridge).await.is_ok());
}

#[tokio::test]
async fn a_call_the_host_cancels_is_cancelled_on_the_server() {
    let mut rig = start(Some(0)).await;
    let params = CallToolRequestParams::new("split-window".to_owned())
        .with_arguments(json!({}).as_object().cloned().unwrap());
    {
        let call = rig.client.0.call_tool(params);
        tokio::pin!(call);
        let peer = &mut rig.peer;
        tokio::select! {
            _ = &mut call => panic!("the call ended before the server answered"),
            (id, _) = async {
                peer.expect_hello().await;
                peer.expect_request().await
            } => assert_eq!(id, 0),
        }
    }
    let (id, request) = rig.peer.expect_request().await;
    assert_eq!((id, request), (1, AgentRequest::Cancel { id: 0 }));
    rig.peer.reply(0, Err("request cancelled".to_owned())).await;
    rig.peer.reply(1, Ok(AgentReply::Done)).await;
    let split = rig.client.split(json!({}));
    let (next, ()) = tokio::join!(split, rig.peer.answer_next(4));
    assert_eq!(next.structured_content, Some(json!({ "pane": "%4" })));
}
