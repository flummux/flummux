//! The action requests an agent sends, mapped in `agent/actions.rs`.

use flummux_protocol::{AgentReply, AgentRequest, PaneDirection, PaneStep};

use super::agent::{Scene, split};
use super::*;

/// What an agent is told for a request this server cannot map yet.
const UNSUPPORTED: &str = "this flummux server does not support this request yet";

/// Every action request but `SplitPane`, in the order they are on the wire.
fn actions_other_than_split() -> [AgentRequest; 17] {
    [
        AgentRequest::NewSession {
            name: Some("n".into()),
            command: None,
            cwd: None,
        },
        AgentRequest::NewWindow {
            session: None,
            command: None,
            cwd: None,
            focus: false,
        },
        AgentRequest::SelectPane {
            pane: None,
            step: Some(PaneStep::Towards(PaneDirection::Left)),
        },
        AgentRequest::SelectWindow { window: None },
        AgentRequest::ResizePane {
            pane: None,
            direction: PaneDirection::Right,
            cells: 2,
        },
        AgentRequest::ZoomPane { window: None },
        AgentRequest::ScrollPane {
            pane: None,
            lines: 3,
        },
        AgentRequest::BreakPane {
            pane: None,
            focus: false,
        },
        AgentRequest::KillPane { pane: Some(0) },
        AgentRequest::DisplayMessage {
            session: None,
            text: "m".into(),
        },
        AgentRequest::DetachClient { session: None },
        AgentRequest::KillSession { session: None },
        AgentRequest::KillWindow { window: None },
        AgentRequest::RenameSession {
            session: None,
            name: "r".into(),
        },
        AgentRequest::RenameWindow {
            window: None,
            name: "r".into(),
        },
        AgentRequest::KillServer,
        AgentRequest::SourceFile { path: None },
    ]
}

#[tokio::test]
async fn actions_other_than_split_are_not_supported_yet() {
    let mut s = Scene::new(Some(0)).await;
    s.each_refused(actions_other_than_split(), UNSUPPORTED)
        .await;
    s.rig.settle().await;
    assert_eq!(s.rig.spawned.lock().unwrap().len(), 1, "nothing was run");
    let created = Ok(AgentReply::PaneCreated { pane: 1 });
    assert_eq!(
        s.ask(split(30, None, false)).await,
        ServerMessage::AgentReply {
            id: 30,
            result: created
        }
    );
}
