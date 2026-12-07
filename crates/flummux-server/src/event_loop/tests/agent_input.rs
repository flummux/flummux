//! What an agent types, mapped in `agent/input.rs`.

use flummux_protocol::{AgentRequest, KeyInput};

use super::agent::Scene;

/// What an agent is told for a request this server cannot map yet.
const UNSUPPORTED: &str = "this flummux server does not support this request yet";

#[tokio::test]
async fn send_keys_is_not_supported_yet() {
    let mut s = Scene::new(Some(0)).await;
    let request = AgentRequest::SendKeys {
        pane: None,
        keys: vec![KeyInput::Text("x".into())],
    };
    s.each_refused([request], UNSUPPORTED).await;
}
