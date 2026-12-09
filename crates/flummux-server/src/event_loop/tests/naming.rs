//! Automatic window naming through the wire: the check of a window's name is
//! a deadline that the event loop acts on, after which none is left.

use super::wire::Wire;
use super::*;

#[test]
fn a_window_is_named_when_its_deadline_is_handled_and_no_deadline_is_left() {
    let mut wire = Wire::connect(test_config(), INPUT_BACKLOG, 1);
    wire.request(1, new_session(true));
    wire.state.start_queued_panes();
    wire.run_in_every_pane("vim");
    wire.state.pane_output(PANE, b"x");
    wire.state.render_dirty();
    let due = wire
        .state
        .next_deadline()
        .expect("a check of the name is due");
    wire.clock.advance(due - wire.clock.now());
    wire.state.handle(StateMsg::Deadline);
    assert_eq!(
        wire.state.next_deadline(),
        None,
        "the check left no past deadline for the loop to wake for"
    );
    wire.queued(1);
    let names = wire.command_line(1, &["list-windows", "-t", "w", "-F", "#{window_name}"]);
    assert_eq!(names, "vim\n");
}
