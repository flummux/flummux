//! The state an agent reports for the pane it runs in, and what is shown.

use flummux_protocol::ReportedState::{self, Idle, Waiting, Working};

use super::*;
use crate::clock::MANUAL_START;
use crate::model::AgentState;

/// What a report gets from an agent started outside any pane.
const NO_PANE: &str = "no pane to report a state for: this agent was not started inside a pane";
const SECOND: Duration = Duration::from_secs(1);

fn report(state: ReportedState) -> AgentRequest {
    AgentRequest::ReportState { state }
}

impl Scene {
    /// The state shown for `%0`, and the second of the test it began in.
    fn state(&self) -> Option<(AgentState, u64)> {
        let shown = self.wire.state.agent_state(PANE);
        shown.map(|(state, since)| (state, since - MANUAL_START))
    }

    /// Asserts that `%0` shows `state`.
    #[track_caller]
    fn assert_shown(&self, state: AgentState) {
        assert_eq!(self.state().map(|(shown, _)| shown), Some(state));
    }

    /// Asserts that `%0` shows `state` and has since second `since`.
    #[track_caller]
    fn assert_since(&self, state: AgentState, since: u64) {
        assert_eq!(self.state(), Some((state, since)));
    }

    /// Has agent client `n` report `state`.
    #[track_caller]
    fn reports(&mut self, n: u64, state: ReportedState) {
        self.send(n, 99, report(state));
        assert_eq!(self.replies(n), [done(99)]);
    }

    /// The scene under the `[agents]` lines `agents` with agent 0 having
    /// reported `working`.
    fn working(agents: &str) -> Scene {
        let mut s = Scene::new(agents);
        s.reports(AGENT, Working);
        s
    }

    /// [`Scene::working`] with agent 0 having reported `idle` after the
    /// person left its pane.
    fn finished(agents: &str) -> Scene {
        let mut s = Scene::working(agents);
        s.person_leaves();
        s.reports(AGENT, Idle);
        s.assert_shown(AgentState::Finished);
        s
    }
}

#[test]
fn an_agent_may_report_its_state_by_default() {
    let mut s = Scene::new("");
    for (id, state) in (1..).zip([Working, Waiting, Idle]) {
        s.send(AGENT, id, report(state));
        assert_eq!(s.replies(AGENT), [done(id)]);
    }
}

#[test]
fn an_agent_outside_any_pane_has_none_to_report_for() {
    let mut s = Scene::outside("");
    s.send(AGENT, 1, report(Working));
    assert_eq!(s.replies(AGENT), [denied(1, NO_PANE)]);
}

#[test]
fn a_person_can_deny_reports() {
    let mut s = Scene::new("deny = [\"agent.state\"]");
    s.send(AGENT, 1, report(Working));
    let replies = s.replies(AGENT);
    let [(1, Err(why))] = &replies[..] else {
        panic!("{replies:?}");
    };
    assert!(why.starts_with("agent.state denied: "), "{why}");
}

#[test]
fn a_pane_shows_the_last_report_and_when_it_changed() {
    let mut s = Scene::new("");
    s.assert_since(AgentState::Unknown, 0);
    for (state, shown, since) in [
        (Working, AgentState::Working, 1),
        (Working, AgentState::Working, 1),
        (Waiting, AgentState::Waiting, 3),
        (Idle, AgentState::Idle, 4),
    ] {
        s.after(SECOND);
        s.reports(AGENT, state);
        s.assert_since(shown, since);
    }
}

#[test]
fn a_pane_without_an_agent_has_no_state() {
    let s = Scene::outside("");
    assert_eq!(s.state(), None);
}

#[test]
fn the_state_outlives_the_connection_that_reported_it_while_another_stays() {
    let mut s = Scene::new("");
    s.second_agent();
    s.reports(SECOND_AGENT, Working);
    s.after(SECOND);
    s.disconnect(SECOND_AGENT);
    s.assert_since(AgentState::Working, 0);
}

#[test]
fn the_state_goes_with_the_last_connection() {
    let mut s = Scene::working("");
    s.disconnect(AGENT);
    assert_eq!(s.state(), None);
    s.after(SECOND);
    s.second_agent();
    s.assert_since(AgentState::Unknown, 1);
}

#[test]
fn the_last_report_of_two_agents_in_one_pane_wins() {
    let mut s = Scene::working("");
    s.second_agent();
    s.assert_shown(AgentState::Working);
    s.reports(SECOND_AGENT, Waiting);
    s.assert_shown(AgentState::Waiting);
    s.reports(AGENT, Working);
    s.assert_shown(AgentState::Working);
}

#[test]
fn the_state_moves_with_its_pane() {
    let mut s = Scene::working("");
    s.after(SECOND);
    s.input(PERSON, b"\x02%");
    s.wire.state.start_queued_panes();
    let moves: [&[&str]; 3] = [
        &["select-pane", "-L"],
        &["break-pane", "-d"],
        &["join-pane", "-d", "-s", "%0", "-t", "%1"],
    ];
    for line in moves {
        s.wire.command_line(OTHER, line);
        s.assert_since(AgentState::Working, 0);
    }
    s.reports(AGENT, Waiting);
    s.assert_since(AgentState::Waiting, 1);
}

#[test]
fn a_closed_pane_takes_its_state_with_it() {
    let mut s = Scene::working("");
    s.input(PERSON, b"\x02%");
    s.wire.state.start_queued_panes();
    s.wire.command_line(OTHER, &["kill-pane", "-t", "%0"]);
    assert_eq!(s.state(), None);
    s.send(AGENT, 1, report(Idle));
    assert_eq!(s.replies(AGENT), [denied(1, "can't find pane: %0")]);
    s.disconnect(AGENT);
    assert_eq!(s.state(), None);
}

#[test]
fn a_finished_pane_is_idle_once_it_is_seen() {
    let mut s = Scene::finished("");
    s.after(SECOND);
    s.assert_since(AgentState::Finished, 0);
    s.person_returns();
    s.assert_since(AgentState::Idle, 1);
    s.person_leaves();
    s.assert_since(AgentState::Idle, 1);
}

#[test]
fn idle_is_finished_only_out_of_view_and_after_other_reports() {
    let cases: [(&[ReportedState], bool, AgentState); 5] = [
        (&[Working, Idle], false, AgentState::Finished),
        (&[Waiting, Idle], false, AgentState::Finished),
        (&[Working, Idle], true, AgentState::Idle),
        (&[Idle], false, AgentState::Idle),
        (&[Working, Idle, Working], false, AgentState::Working),
    ];
    for (reported, in_view, shown) in cases {
        let mut s = Scene::new("");
        if !in_view {
            s.person_leaves();
        }
        for &state in reported {
            s.reports(AGENT, state);
        }
        let state = s.state().map(|(state, _)| state);
        assert_eq!(state, Some(shown), "{reported:?}, in view: {in_view}");
    }
}

#[test]
fn idle_again_changes_nothing() {
    let mut s = Scene::finished("");
    s.after(SECOND);
    s.reports(AGENT, Idle);
    s.assert_since(AgentState::Finished, 0);
    s.person_returns();
    s.person_leaves();
    s.after(SECOND);
    s.reports(AGENT, Idle);
    s.assert_since(AgentState::Idle, 1);
}

#[test]
fn only_the_client_used_last_sees_a_pane() {
    let mut s = Scene::working("");
    s.other_in_its_own_session();
    s.reports(AGENT, Idle);
    s.assert_shown(AgentState::Finished);
    s.input(PERSON, b"x");
    s.assert_shown(AgentState::Idle);
}

#[test]
fn nobody_attached_sees_no_pane() {
    let mut s = Scene::working("");
    s.detach_person();
    s.reports(AGENT, Idle);
    s.assert_shown(AgentState::Finished);
}
