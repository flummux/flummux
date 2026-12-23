use flummux_protocol::{ServerMessage, Size};

use crate::command::Command;
use crate::floating::tests::{Y, float};
use crate::model::ClientId;
use crate::outbox::OutboxReceiver;
use crate::screen::MouseReport;
use crate::state::harness::{
    Harness, P0, P1, PaneId, WindowId, drain_picked, human, select_window, side_by_side,
};
use crate::testing::config_from;

const CLIENT: ClientId = ClientId(1);

/// The mouse level of each `HostModes` waiting in `rx`; every other message
/// is dropped.
fn host_levels(rx: &mut OutboxReceiver) -> Vec<MouseReport> {
    drain_picked(rx, |msg| match msg {
        ServerMessage::HostModes { mouse, .. } => Some(mouse),
        _ => None,
    })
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

/// The levels client 1's host terminal is told after a render.
fn told(h: &mut Harness, rx: &mut OutboxReceiver) -> Vec<MouseReport> {
    h.state.render_dirty();
    host_levels(rx)
}

/// `pane`'s program asks for mode `mode` in SGR form.
fn asks(h: &mut Harness, pane: PaneId, mode: u16) {
    h.state
        .pane_output(pane, format!("\x1b[?{mode}h\x1b[?1006h").as_bytes());
}

/// [`Harness::viewing_pair`], once `%0`'s program has asked for mode `mode`
/// and client 1's host terminal was told `level`.
fn asked(mode: u16, level: MouseReport) -> (Harness, OutboxReceiver) {
    let (mut h, mut rx) = Harness::viewing_pair();
    asks(&mut h, P0, mode);
    assert_eq!(told(&mut h, &mut rx), [level]);
    (h, rx)
}

#[test]
fn with_the_option_off_the_host_reports_what_the_active_panes_program_asked_for() {
    let (mut h, mut rx) = Harness::viewing_pair();
    assert_eq!(told(&mut h, &mut rx), []);
    asks(&mut h, P1, 1003);
    assert_eq!(told(&mut h, &mut rx), [], "%1 is not the active pane");
    for (mode, level) in [
        (1000, MouseReport::Click),
        (1002, MouseReport::Drag),
        (1003, MouseReport::Motion),
    ] {
        asks(&mut h, P0, mode);
        assert_eq!(told(&mut h, &mut rx), [level]);
    }
    h.state.pane_output(P0, b"\x1b[?1003l");
    assert_eq!(told(&mut h, &mut rx), [MouseReport::Off]);
    h.human_selects(1);
    assert_eq!(told(&mut h, &mut rx), [MouseReport::Motion]);
    h.run(human(1), Command::KillPane { pane: P1 }).unwrap();
    assert_eq!(told(&mut h, &mut rx), [MouseReport::Off]);
}

/// Asserts that client 1's terminal, asked for clicks, is told to stop once
/// `cover` ran and asked again once the keys `leave` ended it.
fn assert_off_while(
    (h, rx): &mut (Harness, OutboxReceiver),
    what: &str,
    cover: impl FnOnce(&mut Harness),
    leave: &[u8],
) {
    cover(h);
    assert_eq!(told(h, rx), [MouseReport::Off], "{what} came");
    h.input(1, leave);
    assert_eq!(told(h, rx), [MouseReport::Click], "{what} went");
}

#[test]
fn what_covers_the_active_pane_turns_its_reports_off_until_it_goes() {
    let mut viewed = asked(1000, MouseReport::Click);
    let copy_mode = |h: &mut Harness| {
        let enter = Command::EnterCopyMode {
            pane: P0,
            page_up: false,
            exit_at_bottom: false,
        };
        h.run(human(1), enter).unwrap();
    };
    assert_off_while(&mut viewed, "copy mode", copy_mode, b"q");
    let warning = |h: &mut Harness| {
        h.state
            .display_lasting(CLIENT, "warning: x".into())
            .unwrap();
    };
    assert_off_while(&mut viewed, "a prompt", |h| h.input(1, b"\x02,"), b"\r");
    assert_off_while(&mut viewed, "a warning's box", warning, b"x");
    assert_off_while(&mut viewed, "display-panes", |h| h.input(1, b"\x02q"), b"x");
    assert_off_while(&mut viewed, "choose-tree", |h| h.input(1, b"\x02w"), b"q");
    let (mut h, mut rx) = viewed;
    h.show_message(1, "hi");
    let shown = h.state.clients[&CLIENT].boxes.panels().count();
    assert_eq!(shown, 1, "the message is in a box");
    assert_eq!(told(&mut h, &mut rx), [], "a message's box");
}

#[test]
fn a_window_switch_moves_the_host_to_the_new_active_panes_request() {
    let (mut h, mut rx) = asked(1000, MouseReport::Click);
    h.new_window(0, true);
    assert_eq!(told(&mut h, &mut rx), [MouseReport::Off]);
    h.run(human(1), select_window(WindowId(0))).unwrap();
    assert_eq!(told(&mut h, &mut rx), [MouseReport::Click]);
}

#[test]
fn a_session_switch_moves_the_host_to_the_new_active_panes_request() {
    let (mut h, mut rx) = asked(1000, MouseReport::Click);
    h.create(Some("b"));
    assert_eq!(told(&mut h, &mut rx), [], "the client stays in a");
    for (session, level) in [("b", MouseReport::Off), ("a", MouseReport::Click)] {
        h.attach(1, Some(session)).unwrap();
        assert_eq!(told(&mut h, &mut rx), [level], "in {session}");
    }
}

#[test]
fn each_client_is_asked_by_what_its_own_screen_shows() {
    let (mut h, [mut one, mut two]) = Harness::viewed_twice(Size::new(80, 24));
    asks(&mut h, P0, 1000);
    assert_eq!(told(&mut h, &mut one), [MouseReport::Click]);
    assert_eq!(host_levels(&mut two), [MouseReport::Click]);
    h.state.open_float(ClientId(2), float("q", &[Y], None));
    assert_eq!(told(&mut h, &mut one), []);
    assert_eq!(host_levels(&mut two), [MouseReport::Off]);
}

/// Sends a click on `%0` from client 1's terminal and asserts that `%0` is
/// typed the report as it was sent, in one piece.
fn assert_click_reaches_p0_as_sent(h: &mut Harness) {
    let click = b"\x1b[<0;10;5M";
    h.input(1, click);
    assert_eq!(h.typed(0), [click.to_vec()]);
}

#[test]
fn a_click_goes_from_the_host_to_the_program_that_asked_for_it() {
    let (mut h, _rx) = asked(1000, MouseReport::Click);
    assert_click_reaches_p0_as_sent(&mut h);
}

#[test]
fn a_report_that_arrives_after_the_program_stopped_asking_is_not_typed() {
    let (mut h, mut rx) = asked(1003, MouseReport::Motion);
    h.state.pane_output(P0, b"\x1b[?1003l");
    assert_eq!(told(&mut h, &mut rx), [MouseReport::Off]);
    h.input(1, b"a\x1b[<35;10;5Mb");
    assert_eq!(h.typed(0).concat(), b"ab");
    h.state.apply_config(config_from(""));
    h.input(1, b"a\x1b[<35;10;5Mb");
    assert_eq!(h.typed(0).concat(), b"ab", "after a reload");
}

#[test]
fn a_host_that_was_never_asked_has_its_bytes_typed() {
    let (mut h, mut rx) = Harness::viewing_pair();
    assert_eq!(told(&mut h, &mut rx), []);
    assert_click_reaches_p0_as_sent(&mut h);
}

#[test]
fn a_reload_moves_the_host_between_the_option_and_the_program() {
    let (mut h, mut rx) = asked(1000, MouseReport::Click);
    for (mouse, level) in [(true, MouseReport::Drag), (false, MouseReport::Click)] {
        let config = format!("[options]\nmouse = {mouse}\nstatus = \"off\"\n");
        h.state.apply_config(config_from(&config));
        assert_eq!(
            told(&mut h, &mut rx).last(),
            Some(&level),
            "mouse = {mouse}"
        );
    }
}
