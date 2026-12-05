use flummux_protocol::{AgentRequest, PROTOCOL_VERSION, SplitAxis};

use super::*;

#[tokio::test]
async fn new_session_attach_replies_and_sends_full_frame() {
    let rig = Rig::start();
    let (_rx, first) = rig.join(1, new_session(true)).await;
    assert_eq!(first.size, SIZE);
    assert_eq!(first.runs.len(), usize::from(SIZE.rows));
    // The pane starts at the client's size, not `UNATTACHED_SIZE`.
    assert_eq!(rig.spawns(1).await[0].2, SIZE);
}

#[tokio::test]
async fn pane_output_reaches_attached_client_as_diff() {
    let rig = Rig::start();
    let mut rx = rig.create(1).await;
    rig.output(b"hi").await;
    let update = frame(&mut rx).await;
    assert!(!update.full);
    assert!(update.runs.iter().any(|r| text(r).contains("hi")));
}

#[tokio::test]
async fn terminal_replies_go_back_to_the_pane() {
    let rig = Rig::start();
    let (_rx, mut pane) = rig.create_with_pane().await;
    rig.output(b"\x1b[6n").await;
    assert_eq!(next_write(&mut pane).await, b"\x1b[1;1R");
}

#[tokio::test]
async fn input_is_forwarded_to_the_pane() {
    let rig = Rig::start();
    let _rx = rig.create(1).await;
    let mut pane = rig.pane(PANE).await;
    // A client that is not attached has nowhere to type, so its input is
    // dropped and the first write is client 1's.
    let _idle = rig.connect(2, OUTBOX).await;
    rig.request(2, ClientMessage::Input(b"x".to_vec())).await;
    rig.request(1, ClientMessage::Input(b"ls\r".to_vec())).await;
    assert_eq!(next_write(&mut pane).await, b"ls\r");
}

#[tokio::test]
async fn absurd_wire_sizes_are_bounded_and_the_loop_survives() {
    let rig = Rig::start();
    let huge = Size {
        cols: u16::MAX,
        rows: u16::MAX,
    };
    let cap = Size::new(u16::MAX, u16::MAX);
    let join = ClientMessage::NewSession {
        name: Some("w".into()),
        command: None,
        cwd: None,
        size: huge,
        attach: true,
    };
    let (mut rx, first) = rig.join(1, join).await;
    assert_eq!(first.size, cap);
    assert_eq!(rig.spawns(1).await[0].2, cap);
    rig.request(1, ClientMessage::Resize(huge)).await;
    let _b = rig.join(2, attach_session("w", huge)).await;
    rig.output(b"ok").await;
    let update = frame(&mut rx).await;
    assert_eq!(update.size, cap);
    assert!(update.runs.len() <= usize::from(cap.rows));
}

#[tokio::test]
async fn command_errors_are_reported_not_fatal() {
    let rig = Rig::start();
    let mut rx = rig.connect(1, OUTBOX).await;
    // A request from a client that is not registered does nothing.
    rig.request(9, new_session(false)).await;
    rig.request(1, new_session(false)).await;
    let name = "w".to_owned();
    assert_eq!(recv(&mut rx).await, ServerMessage::SessionCreated { name });
    rig.request(1, attach_session("nope", SIZE)).await;
    let message = "can't find session: nope".to_owned();
    assert_eq!(recv(&mut rx).await, ServerMessage::Error { message });
    rig.request(
        1,
        ClientMessage::Hello {
            version: PROTOCOL_VERSION,
        },
    )
    .await;
    assert!(matches!(recv(&mut rx).await, ServerMessage::Error { .. }));
    // Still running: the session is there to attach to.
    attaches_to_the_one_pane(&rig, &mut rx).await;
}

/// Asserts that client 1 still attaches to session `w` and that no pane
/// was started besides `w`'s first: the requests before it changed nothing.
async fn attaches_to_the_one_pane(rig: &Rig, rx: &mut OutboxReceiver) {
    rig.request(1, attach_session("w", SIZE)).await;
    let name = "w".to_owned();
    assert_eq!(recv(rx).await, ServerMessage::Attached { name });
    rig.settle().await;
    assert_eq!(rig.spawned.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn agent_messages_are_refused_and_change_nothing() {
    let rig = Rig::start();
    let mut rx = rig.connect(1, OUTBOX).await;
    rig.request(1, new_session(false)).await;
    let name = "w".to_owned();
    assert_eq!(recv(&mut rx).await, ServerMessage::SessionCreated { name });
    let refused = || ServerMessage::Error {
        message: "agents are not supported by this server yet".to_owned(),
    };
    let split = |pane| ClientMessage::AgentRequest {
        id: 1,
        request: AgentRequest::SplitPane {
            pane,
            axis: SplitAxis::LeftRight,
            command: None,
            cwd: None,
            focus: true,
        },
    };
    // Before a hello, after one, on the pane that exists, on one that does
    // not, and on "the pane I'm in": each is the same refusal.
    rig.request(1, split(Some(0))).await;
    assert_eq!(recv(&mut rx).await, refused());
    rig.request(
        1,
        ClientMessage::AgentHello {
            origin_pane: Some(0),
            name: Some("agent".into()),
        },
    )
    .await;
    assert_eq!(recv(&mut rx).await, refused());
    for pane in [Some(0), Some(99), None] {
        rig.request(1, split(pane)).await;
        assert_eq!(recv(&mut rx).await, refused());
    }
    // Nothing else happened: no pane was split, and the connection still
    // serves an ordinary request.
    attaches_to_the_one_pane(&rig, &mut rx).await;
}
