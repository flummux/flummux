//! The state an agent reports for the pane it runs in, and what is shown.

use flummux_protocol::ReportedState::{self, Idle, Waiting, Working};

use super::*;

/// What a report gets from an agent started outside any pane.
const NO_PANE: &str = "no pane to report a state for: this agent was not started inside a pane";

fn report(state: ReportedState) -> AgentRequest {
    AgentRequest::ReportState { state }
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
