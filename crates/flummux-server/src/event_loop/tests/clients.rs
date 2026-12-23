use super::*;
use crate::testing::config_from;

/// Client 1 at [`SIZE`] attached to `w`, then client 2 attached to it at a
/// smaller size, which shrinks the session.
async fn rig_with_smaller_second_client() -> (Rig, OutboxReceiver, OutboxReceiver) {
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
async fn a_stalled_client_gets_one_current_full_frame_and_does_not_block_others() {
    let rig = Rig::start();
    let mut a = rig.create_unread(1).await;
    let (mut b, _) = rig.join(2, attach_session("w", SIZE)).await;
    for _ in 0..200 {
        rig.output(b"x").await;
        assert!(!frame(&mut b).await.full);
    }
    rig.settle().await;
    let told = queued(&mut a);
    let (latest, rest) = waiting_frame(&told);
    assert!(rest.is_empty(), "one frame, the latest: {told:?}");
    assert!(latest.full, "a frame never taken is replaced by a full one");
    assert!(draws(latest, 0, 0, 'x') && draws(latest, SIZE.rows - 1, SIZE.cols - 1, 'x'));
    rig.output(b"y").await;
    assert!(
        !frame(&mut a).await.full,
        "a taken frame is the next diff's base"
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

/// Client 1, whose outbox holds one message, attached to session `w`, with
/// its `Attached` and its first frame taken.
async fn attached_with_a_full_outbox(rig: &Rig) -> OutboxReceiver {
    let mut rx = rig.connect_real(1, 1).await;
    rig.request(1, new_session(true)).await;
    let name = "w".to_owned();
    assert_eq!(recv(&mut rx).await, ServerMessage::Attached { name });
    assert!(
        frame(&mut rx).await.full,
        "a full queue holds back no frame"
    );
    rx
}

#[tokio::test]
async fn host_modes_refused_by_a_full_outbox_are_sent_once_it_drains() {
    let rig = Rig::start();
    let mut rx = attached_with_a_full_outbox(&rig).await;
    let client = ClientId(1);
    rig.send(StateMsg::OutboxDrained { client }).await;
    assert_eq!(recv(&mut rx).await, host_modes(MouseReport::Off));
}

#[tokio::test]
async fn a_title_dropped_by_a_full_outbox_is_offered_again() {
    let rig = Rig::start_configured(config_from("[options]\nset-titles = true"));
    let mut rx = attached_with_a_full_outbox(&rig).await;
    let client = ClientId(1);
    let mut title = None;
    for _ in 0..3 {
        rig.send(StateMsg::OutboxDrained { client }).await;
        if let ServerMessage::Title { title: sent } = recv(&mut rx).await {
            title = Some(sent);
            break;
        }
    }
    assert_eq!(title.as_deref(), Some(r#"w:0:sh - """#));
}
