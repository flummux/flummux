use super::*;

#[tokio::test]
async fn dropped_last_frame_is_redrawn_once_the_outbox_drains() {
    let rig = Rig::start();
    let mut rx = rig.connect(1, 2).await;
    rig.request(1, new_session(true)).await;
    // The outbox holds two messages; the third (a frame) is dropped.
    rig.output(b"a").await;
    rig.output(b"b").await;
    rig.settle().await;
    let backlog: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    assert_eq!(backlog.len(), 2);
    // The pane is quiet from here on, as after the end of a burst.
    rig.send(StateMsg::OutboxDrained {
        client: ClientId(1),
    })
    .await;
    let redraw = frame(&mut rx).await;
    assert!(redraw.full);
    assert!(redraw.runs.iter().any(|r| text(r).contains("ab")));
}

/// Client 1 at [`SIZE`] attached to `w`, then client 2 attached to it at a
/// smaller size, which shrinks the session.
async fn rig_with_smaller_second_client() -> (
    Rig,
    mpsc::Receiver<ServerMessage>,
    mpsc::Receiver<ServerMessage>,
) {
    let rig = Rig::start();
    let a = rig.create(1).await;
    let (b, _) = rig.join(2, attach_session("w", Size::new(10, 3))).await;
    (rig, a, b)
}

#[tokio::test]
async fn clients_resized_by_a_reaped_client_are_redrawn_without_another_event() {
    let (rig, mut a, b) = rig_with_smaller_second_client().await;
    assert!(
        frame(&mut a).await.full,
        "the shrink to B's size is redrawn"
    );
    rig.output(b"x").await;
    assert!(!frame(&mut a).await.full);
    // B vanishes without a word; rendering finds its outbox closed and
    // removes it, which grows the session back to A's size.
    drop(b);
    rig.output(b"y").await;
    assert!(!frame(&mut a).await.full);
    assert!(frame(&mut a).await.full, "the regrown layout is redrawn");
}

#[tokio::test]
async fn stalled_client_gets_full_redraw_and_does_not_block_others() {
    let rig = Rig::start();
    let mut a = rig.create(1).await;
    let (mut b, _) = rig.join(2, attach_session("w", SIZE)).await;
    for _ in 0..200 {
        rig.output(b"x").await;
        assert!(!frame(&mut b).await.full);
    }
    let backlog: Vec<_> = std::iter::from_fn(|| a.try_recv().ok()).collect();
    assert_eq!(backlog.len(), OUTBOX);
    assert!(matches!(&backlog[0], ServerMessage::Frame(f) if !f.full));
    rig.output(b"y").await;
    assert!(
        frame(&mut a).await.full,
        "first frame after the gap is full"
    );
    assert!(!frame(&mut b).await.full);
}

#[tokio::test]
async fn shrinking_a_session_redraws_every_attached_client() {
    let (rig, mut a, _b) = rig_with_smaller_second_client().await;
    rig.output(b"z").await;
    let update = frame(&mut a).await;
    assert!(update.full, "a diff could leave the old layout's cells");
    assert_eq!(update.size, SIZE);
}

#[tokio::test]
async fn host_modes_dropped_on_a_full_outbox_are_sent_once_it_drains() {
    let rig = Rig::start();
    let mut rx = rig.connect(1, 1).await;
    rig.request(1, new_session(true)).await;
    let name = "w".to_owned();
    assert_eq!(recv(&mut rx).await, ServerMessage::Attached { name });
    let client = ClientId(1);
    rig.send(StateMsg::OutboxDrained { client }).await;
    assert_eq!(recv(&mut rx).await, host_modes(false));
    rig.send(StateMsg::OutboxDrained { client }).await;
    assert!(frame(&mut rx).await.full);
}
