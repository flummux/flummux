use super::agent::{agent, split};
use super::wire::Wire;
use super::*;

/// Asserts nothing reaches a client for a long stretch of virtual time.
/// With time paused the clock jumps ahead whenever every task is idle,
/// so this ends early only if a timer (the ticker's) makes the state
/// send something.
async fn assert_quiet(rx: &mut OutboxReceiver, why: &str) {
    let quiet = timeout(Duration::from_secs(60), rx.recv()).await;
    assert!(quiet.is_err(), "{why}: got {quiet:?}");
}

#[tokio::test(start_paused = true)]
async fn ticker_runs_only_while_animating() {
    let mut rig = Rig::start();
    let mut rx = rig.create(1).await;
    assert_quiet(&mut rx, "no frames before anything is highlighted").await;
    assert_eq!(rig.ticks.load(Ordering::SeqCst), 0);
    assert!(!rig.animating.has_changed().unwrap());

    let _agent = agent(&rig, 2, Some(0), 0).await;
    assert_eq!(recv(&mut rx).await, focus_asked());
    rig.request(2, split(1, None, false)).await;
    border_drawn(&mut rx).await;
    assert!(rig.animating.has_changed().unwrap());
    assert!(*rig.animating.borrow_and_update());
    rig.output(b"x").await;
    frame(&mut rx).await;
    assert!(
        !rig.animating.has_changed().unwrap(),
        "the flag is only sent when it changes"
    );
    let start = Instant::now();
    for _ in 0..PULSE_TICKS {
        frame(&mut rx).await;
    }
    assert_eq!(start.elapsed(), TICK * u32::try_from(PULSE_TICKS).unwrap());
    assert_quiet(&mut rx, "a steady highlight is not redrawn").await;
    let ticks = rig.ticks.load(Ordering::SeqCst);
    assert_eq!(
        ticks,
        usize::try_from(PULSE_TICKS).unwrap(),
        "no ticks after the pulse"
    );
    assert!(!*rig.animating.borrow_and_update());
}

#[test]
fn a_requested_highlight_ends_at_its_deadline_without_a_tick() {
    let mut wire = Wire::in_session();
    wire.queued(1);
    wire.command_line(1, &["highlight-pane", "-t", "%0", "-d", "500"]);
    assert!(wire.state.is_animating());
    let due = wire
        .state
        .next_deadline()
        .expect("the highlight's end is due");
    wire.clock.advance(due - wire.clock.now());
    wire.state.handle(StateMsg::Deadline);
    assert!(!wire.state.is_animating());
    assert_eq!(wire.state.next_deadline(), None);
}
