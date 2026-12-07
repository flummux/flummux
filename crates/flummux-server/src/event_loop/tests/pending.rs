//! Replies the state answers later than their request arrived, through the
//! wire path: an entry its pane's closing ends, the wait, which the server
//! does not answer yet, an agent's `Cancel`, and the bound on how many
//! replies one agent may have waiting.

use flummux_protocol::{AgentReply, AgentRequest, PanesOf};

use super::agent::{created, reply, split};
use super::wire::Wire;
use super::*;
use crate::state::{Probe, Ticket};

/// The person's client.
const PERSON: u64 = 1;
/// The agent's client, agent 0.
const AGENT: u64 = 2;
/// A client that is connected but has never said hello.
const OUTSIDER: u64 = 3;
/// What a cancelled request is answered.
const CANCELLED: &str = "request cancelled";
/// What an agent with 32 replies waiting is told for any request but
/// `Cancel`.
const FULL: &str = "too many requests waiting for a reply, at most 32 at once: \
                    cancel one or wait for one to be answered";

/// A state run step by step with client 1, a person attached to session
/// `w`, whose `%0` has started, client 2, agent 0, started in `%0`, and
/// client 3, connected and silent.
fn scene() -> Wire {
    let mut wire = Wire::with_agents("", INPUT_BACKLOG, 3);
    wire.request(PERSON, new_session(true));
    wire.state.start_queued_panes();
    wire.queued(PERSON);
    wire.hello(AGENT, Some(0));
    wire.queued(AGENT);
    wire
}

/// Request `id` from an agent: cancel request `of`.
fn cancel(id: u64, of: u64) -> ClientMessage {
    agent_request(id, AgentRequest::Cancel { id: of })
}

/// Request `id` from an agent: `request`.
fn agent_request(id: u64, request: AgentRequest) -> ClientMessage {
    ClientMessage::AgentRequest { id, request }
}

/// What `Cancel` request `id` is answered.
fn done(id: u64) -> ServerMessage {
    reply(id, Ok(AgentReply::Done))
}

/// The ids of every pane, as agent request `id` lists them.
fn pane_ids(wire: &mut Wire, id: u64) -> Vec<u32> {
    let scope = PanesOf::All;
    match wire.ask(AGENT, id, AgentRequest::ListPanes { scope }) {
        Ok(AgentReply::Panes { panes }) => panes.into_iter().map(|pane| pane.id).collect(),
        other => panic!("a listing of panes: {other:?}"),
    }
}

#[test]
fn an_entry_whose_pane_exits_is_ended() {
    let mut wire = scene();
    let probe = Probe {
        pane: Some(PANE),
        deadline: None,
    };
    let ticket = Ticket::agent(ClientId(AGENT), 3);
    wire.state.pending.hold(ticket, Box::new(probe));
    wire.state
        .handle(StateMsg::Pane(PaneEvent::Exited { pane: PANE }));
    let ended = ServerMessage::AgentReply {
        id: 3,
        result: Err("probe: %0 closed".to_owned()),
    };
    assert_eq!(wire.queued(AGENT), [ended]);
    assert!(wire.state.pending.is_empty());
}

#[test]
fn a_wait_is_not_supported_yet() {
    let mut wire = scene();
    let wait = AgentRequest::WaitPane {
        pane: None,
        pattern: None,
        quiet_ms: None,
        until_exit: false,
        timeout_ms: 1000,
    };
    let unsupported = "this flummux server does not support this request yet";
    assert_eq!(wire.ask(AGENT, 1, wait), Err(unsupported.to_owned()));
}

#[test]
fn cancelling_a_start_answers_it_at_once_and_the_pane_still_starts() {
    let mut wire = scene();
    wire.request(AGENT, split(1, None, false));
    assert_eq!(wire.queued(AGENT), [], "%1 is made, its start held");
    wire.request(AGENT, cancel(2, 1));
    let cancelled = [reply(1, Err(CANCELLED.to_owned())), done(2)];
    assert_eq!(wire.queued(AGENT), cancelled);
    wire.state.start_queued_panes();
    assert_eq!(wire.queued(AGENT), [], "nothing more for the split");
    assert_eq!(wire.started(), 2, "%1 started");
    assert_eq!(pane_ids(&mut wire, 3), [0, 1], "%1 is still there");
    assert!(wire.state.pending.is_empty());
}

#[test]
fn cancelling_what_is_not_waiting_only_answers_done() {
    let mut wire = scene();
    wire.request(AGENT, cancel(1, 99));
    assert_eq!(wire.queued(AGENT), [done(1)], "an unknown id");
    wire.request(AGENT, split(2, None, false));
    wire.state.start_queued_panes();
    assert_eq!(wire.queued(AGENT), [created(2, 1)]);
    wire.request(AGENT, cancel(3, 2));
    assert_eq!(wire.queued(AGENT), [done(3)], "an answered id");
    wire.request(AGENT, cancel(4, 4));
    assert_eq!(wire.queued(AGENT), [done(4)], "its own id");
    assert_eq!(pane_ids(&mut wire, 5), [0, 1], "%1 is untouched");
    wire.request(OUTSIDER, cancel(1, 1));
    let not_an_agent = reply(1, Err("not an agent: send AgentHello first".to_owned()));
    assert_eq!(wire.queued(OUTSIDER), [not_an_agent]);
    assert!(wire.state.pending.is_empty());
}

#[test]
fn a_request_reusing_a_waiting_id_is_refused_before_it_runs() {
    let mut wire = scene();
    wire.request(AGENT, split(1, None, false));
    wire.request(AGENT, split(1, None, false));
    let in_use = "request id 1 is already waiting for a reply";
    assert_eq!(wire.queued(AGENT), [reply(1, Err(in_use.to_owned()))]);
    wire.state.start_queued_panes();
    assert_eq!(wire.started(), 2, "the second split made no pane");
    let once = [created(1, 1)];
    assert_eq!(wire.queued(AGENT), once, "the waiting one is answered once");
    assert!(wire.state.pending.is_empty());
}

#[test]
fn at_the_bound_requests_are_refused_and_a_cancel_frees_room() {
    let mut wire = scene();
    let new_session = || AgentRequest::NewSession {
        name: None,
        command: None,
        cwd: None,
    };
    for id in 0..32 {
        wire.request(AGENT, agent_request(id, new_session()));
    }
    assert_eq!(wire.queued(AGENT), [], "every start is held");
    wire.request(AGENT, agent_request(32, new_session()));
    let full = |id| [reply(id, Err(FULL.to_owned()))];
    assert_eq!(wire.queued(AGENT), full(32));
    wire.request(AGENT, agent_request(33, AgentRequest::ListSessions));
    assert_eq!(wire.queued(AGENT), full(33), "a read");
    wire.request(AGENT, cancel(34, 0));
    let cancelled = [reply(0, Err(CANCELLED.to_owned())), done(34)];
    assert_eq!(wire.queued(AGENT), cancelled);
    wire.request(AGENT, agent_request(35, AgentRequest::ListSessions));
    match wire.queued(AGENT).as_slice() {
        [
            ServerMessage::AgentReply {
                id: 35,
                result: Ok(AgentReply::Sessions { sessions }),
            },
        ] => assert_eq!(sessions.len(), 33, "the refused one made no session"),
        told => panic!("a listing of sessions: {told:?}"),
    }
}
