use super::*;

#[tokio::test]
async fn pane_exit_detaches_with_session_exited_and_loop_ends_when_empty() {
    let rig = Rig::start();
    let mut rx = rig.create(1).await;
    rig.send(process_exit(PANE)).await;
    let reason = DetachReason::SessionExited;
    assert_eq!(recv(&mut rx).await, ServerMessage::Detached { reason });
    // The client is still connected, so the loop is still running.
    rig.ends_once_gone(1).await;
}

#[tokio::test]
async fn closed_outbox_is_treated_as_client_gone() {
    let rig = Rig::start();
    drop(rig.create(1).await);
    // Rendering finds the outbox closed and forgets the client, so ending
    // the session leaves nothing and the loop returns.
    rig.output(b"x").await;
    rig.send(process_exit(PANE)).await;
    rig.ends().await;
}

/// Stalls client 1 (its outbox has room for one message, which `Attached`
/// takes while it reads nothing), has `event` handled while it is stalled,
/// then drains the backlog and asserts the outbox is closed: the server
/// dropped the client rather than leaving it connected with its `Detached`
/// lost.
async fn stalled_client_after(event: StateMsg) -> Rig {
    let rig = Rig::start();
    let mut rx = rig.connect_real(1, 1).await;
    rig.request(1, new_session(true)).await;
    rig.settle().await;
    rig.send(event).await;
    rig.settle().await;
    assert!(matches!(
        recv(&mut rx).await,
        ServerMessage::Attached { .. }
    ));
    assert!(matches!(recv(&mut rx).await, ServerMessage::Frame(_)));
    let end = timeout(GUARD, rx.recv()).await.expect("outbox closes");
    assert_eq!(end, None);
    rig
}

/// Connects client `n`, sends `msg` and checks the reply.
async fn assert_new_client_reply(rig: &Rig, n: u64, msg: ClientMessage, reply: ServerMessage) {
    let mut rx = rig.connect(n, OUTBOX).await;
    rig.request(n, msg).await;
    assert_eq!(recv(&mut rx).await, reply);
}

#[tokio::test]
async fn stalled_client_is_dropped_when_its_session_exits() {
    stalled_client_after(process_exit(PANE)).await;
}

#[tokio::test]
async fn stalled_client_is_dropped_when_it_detaches() {
    let client = ClientId(1);
    let msg = ClientMessage::Input(b"\x02d".to_vec());
    let rig = stalled_client_after(StateMsg::ClientRequest { client, msg }).await;
    // The session outlives its last viewer.
    let name = "w".to_owned();
    let attached = ServerMessage::Attached { name };
    assert_new_client_reply(&rig, 2, attach_session("w", SIZE), attached).await;
}

#[tokio::test]
async fn a_frame_waiting_when_the_session_ends_comes_before_detached() {
    let rig = Rig::start();
    let mut rx = rig.create_unread(1).await;
    rig.settle().await;
    rig.output(b"x").await;
    rig.settle().await;
    rig.send(process_exit(PANE)).await;
    rig.settle().await;
    let told = queued(&mut rx);
    let (latest, rest) = waiting_frame(&told);
    assert!(latest.full && draws(latest, 0, 0, 'x'), "{latest:?}");
    let reason = DetachReason::SessionExited;
    assert_eq!(
        rest,
        [ServerMessage::Detached { reason }],
        "Detached is last"
    );
}

#[tokio::test]
async fn unknown_client_gone_does_not_end_an_empty_server() {
    let rig = Rig::start();
    // Nothing was removed, so the empty state is still the startup state.
    rig.send(StateMsg::ClientGone {
        client: ClientId(7),
    })
    .await;
    assert_new_client_reply(&rig, 1, new_session(false), created("w")).await;
}

#[tokio::test]
async fn shutdown_notifies_clients() {
    let rig = Rig::start();
    let mut rx = rig.create(1).await;
    rig.send(StateMsg::Shutdown).await;
    let reason = DetachReason::ServerExiting;
    assert_eq!(recv(&mut rx).await, ServerMessage::Detached { reason });
    rig.ends().await;
}

/// Client `n` connects, and a request it makes is answered: only a
/// running state task can do that.
async fn assert_running(rig: &Rig, n: u64) {
    let mut rx = rig.connect(n, OUTBOX).await;
    rig.request(n, attach_session("nope", SIZE)).await;
    assert!(matches!(recv(&mut rx).await, ServerMessage::Error { .. }));
}

#[tokio::test]
async fn pending_connection_keeps_an_emptied_server_alive() {
    let rig = Rig::start();
    let guard = rig.pending.enter(&rig.tx);
    let _rx = rig.create(1).await;
    rig.send(process_exit(PANE)).await;
    rig.send(StateMsg::ClientGone {
        client: ClientId(1),
    })
    .await;
    // The state is empty now, but a connection may yet register.
    rig.settle().await;
    assert_running(&rig, 2).await;
    rig.send(StateMsg::ClientGone {
        client: ClientId(2),
    })
    .await;
    rig.settle().await;
    assert_running(&rig, 3).await;
    rig.send(StateMsg::ClientGone {
        client: ClientId(3),
    })
    .await;
    rig.settle().await;
    // The connection ends without registering: its wake-up lets the
    // server act on the removal it was holding back on.
    drop(guard);
    rig.ends().await;
}

#[tokio::test]
async fn registration_queued_behind_the_last_removal_keeps_the_server_alive() {
    let (tx, rx) = outbox::recording(OUTBOX);
    let gone = ClientId(1);
    let rig = Rig::start_with(vec![
        connected(gone, outbox::recording(OUTBOX).0),
        StateMsg::ClientGone { client: gone },
        connected(ClientId(2), tx),
    ]);
    let mut rx = rx;
    rig.request(2, new_session(false)).await;
    assert_eq!(recv(&mut rx).await, created("w"));
}

/// A running state whose starter has gone while a connection is pending, and
/// that connection.
async fn starter_gone_while_one_is_pending() -> (Rig, PendingGuard) {
    let rig = Rig::start();
    let guard = rig.pending.enter(&rig.tx);
    rig.send(StateMsg::StarterGone).await;
    rig.settle().await;
    (rig, guard)
}

#[tokio::test]
async fn a_server_nobody_came_to_ends_once_its_starter_is_gone() {
    let rig = Rig::start();
    rig.send(StateMsg::StarterGone).await;
    rig.ends().await;
}

#[tokio::test]
async fn a_greeting_on_its_way_keeps_a_server_whose_starter_is_gone() {
    let (rig, guard) = starter_gone_while_one_is_pending().await;
    let _rx = rig.create_detached(1).await;
    drop(guard);
    rig.settle().await;
    assert_running(&rig, 2).await;
}

#[tokio::test]
async fn a_connection_that_ends_ungreeted_ends_a_server_whose_starter_is_gone() {
    let (rig, guard) = starter_gone_while_one_is_pending().await;
    drop(guard);
    rig.ends().await;
}

#[tokio::test]
async fn a_session_without_a_client_outlives_the_starter() {
    let rig = Rig::with_session_left_alone().await;
    rig.send(StateMsg::StarterGone).await;
    rig.settle().await;
    assert_running(&rig, 2).await;
}
