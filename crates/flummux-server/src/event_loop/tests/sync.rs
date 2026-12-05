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
async fn holding(rig: &Rig) -> OutboxReceiver {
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
async fn assert_flood_drawn(rig: &Rig, rx: &mut OutboxReceiver) {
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

/// A state whose client's pane holds an update, and what must stay alive
/// for the hold to last.
struct Held {
    state: State,
    clock: ManualClock,
    _alive: (Spawned, Receivers, OutboxReceiver),
}

impl Held {
    /// Attaches a client and begins an update in its pane.
    fn new() -> Self {
        let (mut state, spawned, receivers, clock) = fake_state(test_config(), INPUT_BACKLOG);
        let (_client, outbox) = attach_client(&mut state);
        state.pane_read(PANE, BSU.to_vec(), NextRead::new().0);
        Self {
            state,
            clock,
            _alive: (spawned, receivers, outbox),
        }
    }

    /// Drains a batch begun at `started` with fifty reads queued, asserts
    /// that it released the hold, and returns how many reads are left.
    fn drain_flood(&mut self, started: std::time::Instant) -> usize {
        let (mut rx, inbox) = queued_inbox(numbered_lines());
        assert_eq!(
            drain_queued(&mut self.state, &mut rx, &inbox, started),
            Flow::Continue
        );
        assert_eq!(
            self.state.next_deadline(),
            None,
            "the hold was released inside the batch"
        );
        rx.len()
    }

    /// [`Held::drain_flood`] in a batch that starts `due_in` before the hold
    /// falls due, with time moving 1 ms at each clock reading.
    fn drain_flood_with_the_hold_due_in(&mut self, due_in: Duration) -> usize {
        self.clock.advance(HOLD.saturating_sub(due_in));
        let started = self.clock.now();
        self.clock.step_each_read(Duration::from_millis(1));
        self.drain_flood(started)
    }
}

/// Time moves 1 ms with each clock reading, two readings a step (whether a
/// deadline is due, then whether a frame is), and the hold falls due 2 ms
/// after the batch starts, when the frame gap alone would allow about eight
/// steps.
#[test]
fn a_deadline_falling_due_between_steps_ends_the_batch() {
    let mut held = Held::new();
    let left = held.drain_flood_with_the_hold_due_in(Duration::from_millis(2));
    assert!(
        left >= 47,
        "the batch ended within a step of the deadline: {left} left"
    );
}

/// The frame gap and the hold are both up when the batch's first step
/// comes: the deadline still wins, so the render that ends this batch
/// shows the release rather than the one after it.
#[test]
fn a_deadline_due_with_the_frame_gap_is_acted_on_first() {
    let mut held = Held::new();
    let started = held.clock.now();
    held.clock.advance(HOLD);
    let left = held.drain_flood(started);
    assert_eq!(
        left,
        numbered_lines().count(),
        "no step was taken after the deadline"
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

/// The hold falls due while a turn of the pane's backlog is fed: the
/// deadline is handled before any queued message is.
#[test]
fn a_deadline_falling_due_during_a_turn_comes_before_the_next_message() {
    let mut held = Held::new();
    for _ in 0..4 {
        let read = vec![b'x'; 60_000];
        held.state.pane_read(PANE, read, NextRead::new().0);
    }
    assert!(held.state.has_backlog());
    let left = held.drain_flood_with_the_hold_due_in(Duration::from_millis(2));
    assert_eq!(
        left,
        numbered_lines().count(),
        "no message was handled after the deadline"
    );
}
