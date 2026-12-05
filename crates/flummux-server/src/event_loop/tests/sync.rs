use super::keys::attach_client;
use super::reload::frames;
use super::*;

/// Begins a synchronized update (mode 2026).
const BSU: &[u8] = b"\x1b[?2026h";
/// Ends a synchronized update.
const ESU: &[u8] = b"\x1b[?2026l";
/// How long an update may hold its pane's frames, as documented.
const HOLD: Duration = Duration::from_millis(150);

/// Attaches client 1 to a new session whose pane then holds an update with
/// `x` in it, and takes the frame the hold's start draws.
async fn holding(rig: &Rig) -> mpsc::Receiver<ServerMessage> {
    let mut rx = rig.create(1).await;
    rig.output(&[BSU, b"x"].concat()).await;
    let held = frame(&mut rx).await;
    assert!(!draws(&held, 0, 0, 'x'), "the update is held");
    rx
}

/// Fills the inbox with fifty reads of the held pane. Nothing here awaits,
/// so the state task sees them all queued.
fn flood(rig: &Rig) {
    for msg in numbered_lines() {
        rig.tx.try_send(msg).expect("inbox has room");
    }
}

/// Asserts that the reads the flood queued are all fed and drawn in the
/// end: some frame left in `rx`, once the state task has handled everything
/// sent to it, draws the last of them.
async fn assert_flood_drawn(rig: &Rig, rx: &mut mpsc::Receiver<ServerMessage>) {
    rig.settle().await;
    let later: String = frames(rx)
        .iter()
        .flat_map(|update| update.runs.iter().map(text))
        .collect();
    assert!(later.contains("49"), "the last read is drawn: {later:?}");
}

/// The time passed while the loop waited: the first read wakes it, and the
/// batch it starts ends on the deadline before its first step.
#[tokio::test(start_paused = true)]
async fn a_hold_due_while_output_floods_in_is_released_after_one_step() {
    let rig = Rig::start();
    let mut rx = holding(&rig).await;
    rig.clock.advance(HOLD);
    flood(&rig);
    let released = frame(&mut rx).await;
    assert!(draws(&released, 0, 0, 'x'), "the held output is shown");
    assert!(
        draws(&released, 1, 0, '0'),
        "the read that woke the loop is in it"
    );
    assert!(
        !draws(&released, 2, 0, '1'),
        "no step after the deadline was taken"
    );
    assert_flood_drawn(&rig, &mut rx).await;
}

/// A batch that begins with the deadline is that message alone.
#[tokio::test(start_paused = true)]
async fn a_deadline_first_batch_renders_alone() {
    let rig = Rig::start();
    let mut rx = holding(&rig).await;
    rig.clock.advance(HOLD);
    rig.tx.try_send(StateMsg::Deadline).expect("inbox has room");
    flood(&rig);
    let released = frame(&mut rx).await;
    assert!(draws(&released, 0, 0, 'x'), "the held output is shown");
    assert!(
        !draws(&released, 1, 0, '0'),
        "the queued output waits for the next batch"
    );
    assert_flood_drawn(&rig, &mut rx).await;
}

/// Time moves 1 ms with each clock reading, two readings a step (whether a
/// frame is due, then whether a deadline is), and the hold falls due 2 ms
/// after the batch starts, when the frame gap alone would allow about eight
/// steps.
#[test]
fn a_deadline_falling_due_between_steps_ends_the_batch() {
    let (mut state, _spawned, _receivers, clock) = fake_state(test_config(), INPUT_BACKLOG);
    let (_client, _outbox) = attach_client(&mut state);
    state.pane_read(PANE, BSU.to_vec(), NextRead::new().0);
    clock.advance(HOLD.saturating_sub(Duration::from_millis(2)));
    let started = clock.now();
    clock.step_each_read(Duration::from_millis(1));
    let (mut rx, inbox) = queued_inbox(numbered_lines());
    assert_eq!(
        drain_queued(&mut state, &mut rx, &inbox, started),
        Flow::Continue
    );
    assert_eq!(
        state.next_deadline(),
        None,
        "the hold was released inside the batch"
    );
    assert!(
        rx.len() >= 47,
        "the batch ended within a step of the deadline: {} left",
        rx.len()
    );
}

#[tokio::test(start_paused = true)]
async fn a_hold_the_program_ends_is_released_at_once() {
    let rig = Rig::start();
    let mut rx = holding(&rig).await;
    rig.output(ESU).await;
    assert!(
        draws(&frame(&mut rx).await, 0, 0, 'x'),
        "the update is shown"
    );
}

#[tokio::test(start_paused = true)]
async fn a_hold_in_one_pane_does_not_hold_another() {
    let rig = Rig::start();
    let (mut rx, _first, _second) = rig.create_split().await;
    rig.settle().await;
    frames(&mut rx);
    rig.output(&[BSU, b"x"].concat()).await;
    frame(&mut rx).await;
    rig.output_to(PaneId(1), b"y").await;
    let other = frame(&mut rx).await;
    let shown: Vec<String> = other.runs.iter().map(text).collect();
    assert!(
        shown.iter().any(|run| run.contains('y')),
        "the other pane is drawn: {shown:?}"
    );
    assert!(
        !shown.iter().any(|run| run.contains('x')),
        "the held pane is not: {shown:?}"
    );
}
