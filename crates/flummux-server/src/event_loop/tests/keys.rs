use super::*;

/// Sends `input` as client 1 and checks the client is detached by request.
async fn assert_input_detaches(rig: &Rig, rx: &mut mpsc::Receiver<ServerMessage>, input: &[u8]) {
    rig.request(1, ClientMessage::Input(input.to_vec())).await;
    let reason = DetachReason::Requested;
    assert_eq!(recv(rx).await, ServerMessage::Detached { reason });
}

#[tokio::test]
async fn prefix_d_from_client_detaches_it() {
    let rig = Rig::start();
    let mut rx = rig.create(1).await;
    assert_input_detaches(&rig, &mut rx, b"\x02d").await;
}

/// Whether `update` draws `ch` at `row`, `col`.
fn draws(update: &FrameUpdate, row: u16, col: u16, ch: char) -> bool {
    update.runs.iter().any(|run| {
        let cell = col
            .checked_sub(run.col)
            .and_then(|first| run.cells.get(usize::from(first)));
        run.row == row && cell.is_some_and(|c| c.ch == ch)
    })
}

/// Asserts that nothing has been written to `pane` so far.
fn assert_no_write(pane: &mut mpsc::Receiver<PaneRequest>) {
    while let Ok(request) = pane.try_recv() {
        assert!(matches!(request, PaneRequest::Resize(_)), "{request:?}");
    }
}

#[tokio::test]
async fn prefix_percent_splits_the_active_pane() {
    let rig = Rig::start();
    let (mut rx, mut first) = rig.create_with_pane().await;
    rig.input(1, b"\x02%").await;
    loop {
        let update = frame(&mut rx).await;
        if draws(&update, 0, 10, '│') {
            break;
        }
    }
    let spawned = rig.spawned.lock().unwrap().clone();
    assert_eq!(spawned.len(), 2);
    assert_eq!(spawned[1].0, PaneId(1));
    assert_eq!(spawned[1].2, Size { cols: 9, rows: 5 });
    assert_no_write(&mut first);
}

#[tokio::test]
async fn prefix_c_opens_a_window_that_receives_typing() {
    let rig = Rig::start();
    let (mut rx, mut first) = rig.create_with_pane().await;
    rig.output(b"old").await;
    rig.input(1, b"\x02cnew").await;
    rig.settle().await;
    let spawned = rig.spawned.lock().unwrap().clone();
    assert_eq!(spawned.len(), 2);
    assert_eq!(spawned[1].0, PaneId(1));
    assert_eq!(spawned[1].2, SIZE);
    let mut second = rig.pane(PaneId(1));
    assert_eq!(next_write(&mut second).await, b"new");
    assert_no_write(&mut first);
    let mut shown = String::new();
    while let Ok(ServerMessage::Frame(update)) = rx.try_recv() {
        shown = update.runs.iter().map(text).collect();
    }
    assert_ne!(shown, "", "a frame was sent");
    assert!(!shown.contains("old"), "the new window is shown: {shown:?}");
}

#[tokio::test]
async fn unbound_prefix_key_is_swallowed() {
    let rig = Rig::start();
    let (_rx, mut pane) = rig.create_with_pane().await;
    rig.input(1, b"\x02x").await;
    rig.input(1, b"y").await;
    assert_eq!(next_write(&mut pane).await, b"y");
}

#[tokio::test]
async fn typing_goes_to_the_newly_focused_pane() {
    let rig = Rig::start();
    let (_rx, mut first) = rig.create_with_pane().await;
    rig.input(1, b"\x02%ab").await;
    rig.settle().await;
    let mut second = rig.pane(PaneId(1));
    assert_eq!(next_write(&mut second).await, b"ab");
    assert_no_write(&mut first);
    rig.input(1, b"\x02;c").await;
    assert_eq!(next_write(&mut first).await, b"c");
    assert_no_write(&mut second);
}

#[tokio::test]
async fn detach_works_when_the_pane_queue_is_full() {
    let rig = Rig::start();
    let mut rx = rig.create(1).await;
    // The fake pane's queue holds 16 requests and nothing drains it.
    for _ in 0..16 {
        rig.request(1, ClientMessage::Input(b"x".to_vec())).await;
    }
    assert_input_detaches(&rig, &mut rx, b"x\x02d").await;
}
