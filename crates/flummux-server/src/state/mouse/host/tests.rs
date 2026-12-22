use flummux_protocol::ServerMessage;

use crate::command::Command;
use crate::model::ClientId;
use crate::outbox::OutboxReceiver;
use crate::screen::MouseReport;
use crate::state::harness::{Harness, P1, human, side_by_side};

const CLIENT: ClientId = ClientId(1);

/// The mouse level of each `HostModes` waiting in `rx`; every other message
/// is dropped.
fn host_levels(rx: &mut OutboxReceiver) -> Vec<MouseReport> {
    std::iter::from_fn(|| rx.try_recv().ok())
        .filter_map(|msg| match msg {
            ServerMessage::HostModes { mouse, .. } => Some(mouse),
            _ => None,
        })
        .collect()
}

/// [`side_by_side`] with `%1` asking for all motion, once the client has
/// been told to report it.
fn showing_a_pane_that_wants_motion() -> (Harness, OutboxReceiver) {
    let (mut h, mut rx) = side_by_side();
    host_levels(&mut rx);
    h.state.pane_output(P1, b"\x1b[?1003h");
    h.state.render_dirty();
    assert_eq!(host_levels(&mut rx), [MouseReport::Motion]);
    (h, rx)
}

#[test]
fn host_motion_follows_the_panes_on_show() {
    let (mut h, mut rx) = showing_a_pane_that_wants_motion();
    h.state.render_dirty();
    assert_eq!(host_levels(&mut rx), [], "sent only when it changes");
    h.zoom();
    h.state.render_dirty();
    assert_eq!(host_levels(&mut rx), [MouseReport::Drag], "%1 is hidden");
    h.zoom();
    h.state.render_dirty();
    assert_eq!(host_levels(&mut rx), [MouseReport::Motion], "%1 is back");

    let (mut h, mut rx) = Harness::viewing_pair();
    host_levels(&mut rx);
    h.state.pane_output(P1, b"\x1b[?1003h");
    h.state.render_dirty();
    assert_eq!(host_levels(&mut rx), [], "the mouse option is off");
    assert_eq!(h.state.host_mouse(CLIENT), MouseReport::Off);
}

#[test]
fn a_detached_client_is_not_sent_host_modes_for_motion() {
    let (mut h, mut rx) = showing_a_pane_that_wants_motion();
    let detach = Command::DetachClient {
        client: CLIENT,
        from: None,
    };
    h.run(human(1), detach).unwrap();
    h.state.render_dirty();
    assert_eq!(host_levels(&mut rx), []);
}
