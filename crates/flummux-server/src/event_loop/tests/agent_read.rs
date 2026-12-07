//! What an agent reads, mapped in `agent/read.rs`.

use flummux_protocol::{AgentRequest, PanesOf, WindowsOf};

use super::agent::Scene;

/// What an agent is told for a request this server cannot map yet.
const UNSUPPORTED: &str = "this flummux server does not support this request yet";

#[tokio::test]
async fn reads_are_not_supported_yet() {
    let mut s = Scene::new(Some(0)).await;
    let reads = [
        AgentRequest::CapturePane {
            pane: None,
            start: Some(0),
            end: None,
            styles: false,
        },
        AgentRequest::ListSessions,
        AgentRequest::ListWindows {
            scope: WindowsOf::All,
        },
        AgentRequest::ListPanes {
            scope: PanesOf::All,
        },
    ];
    s.each_refused(reads, UNSUPPORTED).await;
}
