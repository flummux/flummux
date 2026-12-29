//! Tests of `next-agent`, which takes a client to a pane by the steps of a
//! choice in a tree.

use std::time::Duration;

use flummux_protocol::ReportedState;

use super::choice::{looking_at, open, two_sessions};
use crate::model::{ClientId, PaneId, SessionId, WindowId};
use crate::outbox::OutboxReceiver;
use crate::state::harness::{Harness, agent, human, select_window, set_option};
use crate::testing::config_from;

const NONE: &str = "no agent is waiting";
const P0: (SessionId, WindowId, PaneId) = (SessionId(0), WindowId(0), PaneId(0));
const P1: (SessionId, WindowId, PaneId) = (SessionId(0), WindowId(0), PaneId(1));
const P2: (SessionId, WindowId, PaneId) = (SessionId(0), WindowId(1), PaneId(2));
const P3: (SessionId, WindowId, PaneId) = (SessionId(1), WindowId(2), PaneId(3));

/// [`two_sessions`] with `a` bound to `binding`, and an agent in each of
/// `panes`, which began to wait a second after the one before it. The agent
/// in `%n` is client `10 + n`. The receivers are client 1's outbox, then the
/// agents'.
fn waiting_bound(binding: &str, panes: &[u32]) -> (Harness, Vec<OutboxReceiver>) {
    let (mut h, rx) = two_sessions(config_from(&format!("[bindings]\na = {binding}\n")));
    let mut rxs = vec![rx];
    for &pane in panes {
        rxs.push(h.agent_in(10 + u64::from(pane), pane, ReportedState::Waiting));
        h.clock.advance(Duration::from_secs(1));
    }
    (h, rxs)
}

/// [`waiting_bound`] with `a` bound to a plain `next-agent`.
fn waiting_in(panes: &[u32]) -> (Harness, Vec<OutboxReceiver>) {
    waiting_bound("\"next-agent\"", panes)
}

/// Has client 1 press the key once and asserts that it then looks at `place`.
#[track_caller]
fn press(h: &mut Harness, place: (SessionId, WindowId, PaneId)) {
    h.input(1, b"\x02a");
    assert_eq!(looking_at(h), place);
}

#[test]
fn the_longest_wait_comes_first_and_the_order_wraps() {
    let (mut h, _rxs) = waiting_in(&[3, 1, 2]);
    for place in [P3, P1, P2, P3] {
        press(&mut h, place);
    }
}

#[test]
fn agents_that_began_together_go_by_pane_id() {
    let (mut h, _rxs) = waiting_in(&[]);
    let _agents = [2, 1].map(|pane| h.agent_in(u64::from(pane) + 10, pane, ReportedState::Waiting));
    for place in [P1, P2, P1] {
        press(&mut h, place);
    }
}

#[test]
fn only_a_waiting_agent_is_gone_to() {
    let (mut h, _rxs) = waiting_in(&[]);
    let _agents = [
        h.agent_in(11, 1, ReportedState::Working),
        h.agent_in(12, 2, ReportedState::Working),
        h.agent_in(13, 3, ReportedState::Idle),
    ];
    h.report(12, ReportedState::Idle);
    h.zoom();
    press(&mut h, P0);
    assert_eq!(h.shown(1).as_deref(), Some(NONE));
    assert!(h.window_of(0).zoomed);
}

#[test]
fn the_only_agent_waiting_in_the_active_pane_keeps_the_client_there() {
    let (mut h, _rxs) = waiting_in(&[0]);
    for _ in 0..2 {
        press(&mut h, P0);
        assert_eq!(h.shown(1), None);
    }
}

#[test]
fn an_agent_that_stops_waiting_is_passed_over() {
    let (mut h, _rxs) = waiting_in(&[1, 2, 3]);
    press(&mut h, P1);
    h.report(11, ReportedState::Working);
    press(&mut h, P2);
    h.state.remove_client(ClientId(13));
    press(&mut h, P2);
}

#[test]
fn an_agent_ahead_that_stops_waiting_is_skipped() {
    let (mut h, _rxs) = waiting_in(&[1, 2, 3]);
    press(&mut h, P1);
    h.report(12, ReportedState::Working);
    press(&mut h, P3);
}

#[test]
fn presses_in_one_read_each_move_on() {
    let repeating = "{ command = \"next-agent\", repeat = true }";
    for (binding, keys) in [
        ("\"next-agent\"", &b"\x02a\x02a"[..]),
        (repeating, b"\x02aa"),
    ] {
        let (mut h, _rxs) = waiting_bound(binding, &[3, 1, 2]);
        h.input(1, keys);
        assert_eq!(looking_at(&h), P1, "{binding}");
    }
}

#[test]
fn leaving_a_session_that_ends_still_arrives() {
    let (mut h, _rxs) = waiting_in(&[3, 1]);
    h.run(human(1), set_option(0, "destroy-unattached", Some("on")))
        .unwrap();
    press(&mut h, P3);
    assert_eq!(h.state.locate(PaneId(1)), None);
    press(&mut h, P3);
}

#[test]
fn another_pane_unzooms_its_window() {
    let (mut h, _rxs) = waiting_in(&[1]);
    h.zoom();
    press(&mut h, P1);
    assert!(!h.window_of(0).zoomed);
}

#[test]
fn the_active_pane_of_a_zoomed_window_stays_zoomed() {
    let (mut h, _rxs) = waiting_in(&[0]);
    h.zoom();
    h.run(human(1), select_window(WindowId(1))).unwrap();
    press(&mut h, P0);
    assert!(h.window_of(0).zoomed);
}

#[test]
fn an_agent_goes_to_a_waiting_agent_only_with_the_kind_of_the_move() {
    for (pane, place, kind) in [
        (1, P1, "pane.focus"),
        (2, P2, "window.focus"),
        (3, P3, "client.attach"),
    ] {
        for (allow, shown) in [
            (vec!["client.message"], P0),
            (vec!["client.message", kind], place),
        ] {
            let config = config_from(&format!("[agents]\nallow = {allow:?}\n"));
            let (mut h, _rx) = two_sessions(config);
            let _agent = h.agent_in(10, pane, ReportedState::Waiting);
            open(&mut h, agent(7), Some("next-agent"));
            h.input(1, b"0");
            assert_eq!(looking_at(&h), shown, "{allow:?}");
            let refused = h.shown(1).is_some_and(|text| text.contains(kind));
            assert_eq!(refused, shown == P0, "{allow:?}");
        }
    }
}
