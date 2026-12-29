//! `list-agent-activity` through the wire path: a command line, answered by
//! the state.

use std::time::Duration;

use flummux_protocol::AgentRequest;

use super::agent::split;
use super::wire::Wire;
use super::*;
use crate::model::AgentId;
use crate::state::{AgentEvent, Effect};

/// The command line that lists everything.
const ASK: &[&str] = &["list-agent-activity"];

/// Client 1, whose listing of what agents did is still to be written.
fn asked() -> Wire {
    let mut wire = Wire::with_agents("", INPUT_BACKLOG, 1);
    wire.request(1, command(ASK, None));
    assert_eq!(wire.queued(1), [], "the text is still being written");
    wire
}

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
    assert_eq!(wire.command_line(1, ASK), all);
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
    assert_eq!(wire.command_line(1, ASK), "");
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

/// The answer to a command line that failed as `error`.
fn failed(error: &str) -> ServerMessage {
    ServerMessage::CommandResult {
        error: Some(error.into()),
        output: String::new(),
    }
}

#[test]
fn a_listing_cut_short_by_a_stop_is_answered_once() {
    let mut wire = asked();
    wire.state.handle(StateMsg::Shutdown);
    wire.write_listings();
    let mut told = wire.queued(1);
    told.retain(|msg| matches!(msg, ServerMessage::CommandResult { .. }));
    assert_eq!(told, [failed("server exited")]);
}

#[test]
fn a_listing_whose_client_left_is_dropped() {
    let mut wire = asked();
    let client = ClientId(1);
    wire.state.handle(StateMsg::ClientGone { client });
    wire.settled();
    wire.write_listings();
    wire.settled();
    assert_eq!(wire.queued(1), []);
}

#[test]
fn a_listing_that_could_not_be_written_is_an_error() {
    let mut wire = asked();
    let effects = wire.state.take_effects();
    let [Effect::WriteActivity { ticket, .. }] = effects.as_slice() else {
        panic!("one listing to write: {effects:?}");
    };
    wire.state.handle(StateMsg::ActivityWritten {
        ticket: *ticket,
        result: Err("lost".into()),
    });
    assert_eq!(wire.queued(1), [failed("lost")]);
    wire.settled();
}
