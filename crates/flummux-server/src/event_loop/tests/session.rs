use flummux_protocol::{AgentRequest, PROTOCOL_VERSION};

use super::wire::Wire;
use super::*;
use crate::testing::config_from;

#[tokio::test]
async fn new_session_attach_replies_and_sends_full_frame() {
    let rig = Rig::start();
    let (_rx, first) = rig.join(1, new_session(true)).await;
    assert_eq!(first.size, SIZE);
    assert_eq!(first.runs.len(), usize::from(SIZE.rows));
    // The pane starts at the client's size, not `default-size`.
    assert_eq!(rig.spawns(1).await[0].2, SIZE);
}

#[test]
fn detached_sessions_start_at_default_size() {
    let default = Size::new(100, 30);
    for (mode, attached) in [("smallest", SIZE), ("latest", SIZE), ("manual", default)] {
        let toml = format!("[options]\ndefault-size = \"100x30\"\nwindow-size = \"{mode}\"\n");
        let mut wire = Wire::connect(config_from(&toml), INPUT_BACKLOG, 3);
        wire.request(1, new_detached("d"));
        wire.request(2, new_session(true));
        wire.state.start_queued_panes();
        wire.hello(3, None);
        wire.queued(3);
        let agents = AgentRequest::NewSession {
            name: None,
            command: None,
            cwd: None,
        };
        assert!(wire.ask(3, 1, agents).is_ok(), "{mode}");
        assert_eq!(
            wire.start_sizes(),
            [default, attached, default],
            "new -d, new, and an agent's new-session under {mode}"
        );
    }
}

#[tokio::test]
async fn pane_output_reaches_attached_client_as_diff() {
    let rig = Rig::start();
    let mut rx = rig.create(1).await;
    shows_output(&rig, &mut rx).await;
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
    let join = ClientMessage::NewSession(NewSession {
        name: Some("w".into()),
        attach: Some(terminal(huge)),
        ..NewSession::default()
    });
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
    assert_eq!(recv(&mut rx).await, created("w"));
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

#[test]
fn an_attach_to_a_missing_session_still_records_the_clients_size() {
    let mut wire = Wire::in_session();
    wire.queued(1);
    let grown = Size::new(SIZE.cols + 5, SIZE.rows + 3);
    wire.request(1, attach_session("nope", grown));
    wire.state.render_dirty();
    let message = "can't find session: nope".to_owned();
    let told = wire.queued(1);
    assert!(told.contains(&ServerMessage::Error { message }), "{told:?}");
    let drawn = |msg: &ServerMessage| matches!(msg, ServerMessage::Frame(f) if f.size == grown);
    assert!(told.iter().any(drawn), "{told:?}");
}

#[tokio::test]
async fn new_session_named_like_an_id_attaches_to_itself() {
    let (rig, _w) = Rig::with_viewer().await;
    let mut rx = rig.connect(2, OUTBOX).await;
    let join = ClientMessage::NewSession(NewSession {
        name: Some("$0".into()),
        attach: Some(terminal(SIZE)),
        ..NewSession::default()
    });
    rig.request(2, join).await;
    // Attaching by name would read `$0` as the id of `w`.
    let name = "$0".to_owned();
    assert_eq!(recv(&mut rx).await, ServerMessage::Attached { name });
}
