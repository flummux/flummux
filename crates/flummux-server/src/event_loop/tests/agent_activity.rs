//! `list-agent-activity` through the wire path: a command line, answered by
//! the state.

use std::time::Duration;

use flummux_protocol::AgentRequest;

use super::agent::split;
use super::wire::Wire;
use super::*;
use crate::model::AgentId;
use crate::state::AgentEvent;

#[test]
fn the_command_line_lists_what_an_agent_did() {
    let mut wire = Wire::with_agents("", INPUT_BACKLOG, 2);
    wire.request(1, new_session(false));
    wire.state.start_queued_panes();
    wire.queued(1);
    wire.hello(2, Some(0));
    wire.request(2, split(1, None, false));
    wire.state.start_queued_panes();
    wire.queued(2);
    wire.clock.advance(Duration::from_secs(5));
    for id in 2..4 {
        let kill = AgentRequest::KillPane { pane: Some(0) };
        assert!(wire.ask(2, id, kill).is_err());
    }

    let all = "\
1700000000 agent 0 \"test agent\": connected in %0
1700000000 agent 0 \"test agent\": pane.split %0: allowed
1700000005 agent 0 \"test agent\": pane.kill %0: denied: agents may not close a pane they did not create unless allowed in [agents] allow (x2)
";
    assert_eq!(wire.command_line(1, &["list-agent-activity"]), all);
    let mut only = |agent| wire.command_line(1, &["list-agent-activity", "-a", agent]);
    assert_eq!(only("0"), all);
    assert_eq!(only("1"), "");
    let denied = all.lines().last().unwrap();
    assert_eq!(
        wire.command_line(1, &["list-agent-activity", "-d"]),
        format!("{denied}\n")
    );
}

#[test]
fn nothing_is_listed_before_an_agent_connects() {
    let mut wire = Wire::with_agents("", INPUT_BACKLOG, 1);
    assert_eq!(wire.command_line(1, &["list-agent-activity"]), "");
}

#[test]
fn the_dropped_line_stands_alone_when_no_entry_is_left() {
    let mut wire = Wire::with_agents("", INPUT_BACKLOG, 1);
    for n in 0..201 {
        let event = if n % 2 == 0 {
            AgentEvent::Connected
        } else {
            AgentEvent::Left
        };
        wire.state.agent_history.record(n, Some(AgentId(0)), event);
    }
    assert_eq!(
        wire.command_line(1, &["list-agent-activity", "-a", "9"]),
        "older entries dropped: 1 (all agents)\n"
    );
}
