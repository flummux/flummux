//! The confirmation prompt with an agent's request for every client of a
//! session, when a client leaves the session before the person answers.

use super::*;
use crate::command::{CommandKind, CommandTarget};
use crate::model::SessionId;

/// The `[agents]` lines that ask about both requests.
const REQUEST_BOTH: &str = "request = [\"client.message\", \"client.detach\"]";
/// The reply when no client asked about shows `$0` any more.
const NONE_LEFT: &str = "every client asked about has left $0";

/// The ways client `n` stops showing `$0`: it disconnects, moves to `v`, or
/// detaches and stays connected.
const LEAVE: [fn(&mut Scene, u64); 3] = [
    |s, n| {
        let client = ClientId(n);
        s.wire.state.handle(StateMsg::ClientGone { client });
    },
    |s, n| {
        s.wire.request(n, attach_session("v", BIG));
    },
    |s, n| s.input(n, b"\x02d"),
];

/// A request to detach the clients of session `$0`.
fn detach() -> AgentRequest {
    AgentRequest::DetachClient { session: Some(0) }
}

/// The scene of [`with_two_clients`] with `v` (`%1`) shown by nobody, in which
/// agent 0's request 1, `request`, is asked of client `asked`.
fn asking(request: AgentRequest, asked: u64) -> Scene {
    let mut s = with_two_clients(REQUEST_BOTH);
    s.make_v();
    s.input(asked, b"x");
    s.send(AGENT, 1, request);
    assert_eq!(s.prompts(asked).len(), 1, "asked");
    s
}

/// Has client `n` stop showing `$0` as `leave` does, and looks past what it
/// is sent for that.
fn left(s: &mut Scene, n: u64, leave: fn(&mut Scene, u64)) {
    leave(s, n);
    s.wire.shown(n);
}

/// The scenes in which one of the two clients left `$0` while the other was
/// asked about `request`, whose `y` had agent 0 answered `Done`: one for each
/// way to leave and each of the two, with the client asked and the one that
/// left.
fn allowed_after_one_left(request: fn() -> AgentRequest) -> Vec<(Scene, u64, u64)> {
    let mut scenes = Vec::new();
    for (way, leave) in LEAVE.into_iter().enumerate() {
        for (asked, gone) in [(OTHER, PERSON), (PERSON, OTHER)] {
            let mut s = asking(request(), asked);
            left(&mut s, gone, leave);
            s.answer(asked, b"y");
            assert_eq!(s.replies(AGENT), [done(1)], "way {way}, {gone} left");
            scenes.push((s, asked, gone));
        }
    }
    scenes
}

#[test]
fn a_confirmed_message_skips_a_client_that_left() {
    for (mut s, asked, gone) in allowed_after_one_left(say_hi) {
        assert!(shows(&mut s, asked, "hi"), "{gone} left");
        assert_eq!(s.wire.state.line_on(ClientId(gone)), None, "{gone} left");
    }
}

#[test]
fn a_confirmed_detach_skips_a_client_that_left() {
    for (mut s, asked, gone) in allowed_after_one_left(detach) {
        s.wire.assert_detached_from("w", &[asked]);
        assert_eq!(s.wire.shown(gone).1, None, "{gone} left");
    }
}

/// The scene in which the person allowed agent 0's request 1, `request`,
/// after both clients asked about left `$0`, the person for `v`, and client 5
/// came to `$0`.
fn allowed_after_both_left(request: AgentRequest) -> Scene {
    let mut s = asking(request, PERSON);
    let [disconnect, move_to_v, _] = LEAVE;
    s.wire.attach(5, "w");
    left(&mut s, OTHER, disconnect);
    left(&mut s, PERSON, move_to_v);
    s.answer(PERSON, b"y");
    assert_eq!(s.replies(AGENT), [denied(1, NONE_LEFT)]);
    s
}

#[test]
fn a_confirmed_request_that_reaches_no_client_fails() {
    for request in [say_hi(), detach()] {
        let s = allowed_after_both_left(request);
        let person = ClientId(PERSON);
        assert_eq!(s.wire.state.line_on(person), None);
        assert_eq!(s.wire.state.clients_attached_to(SessionId(1)), [person]);
        let newcomer = [ClientId(5)];
        assert_eq!(s.wire.state.clients_attached_to(SessionId(0)), newcomer);
    }
}

#[test]
fn a_confirmed_request_reaches_only_the_clients_asked_about() {
    let mut s = asking(say_hi(), PERSON);
    s.wire.attach(5, "w");
    s.wire.request(OTHER, attach_session("v", BIG));
    s.wire.request(OTHER, attach_session("w", BIG));
    s.answer(PERSON, b"y");
    assert_eq!(s.replies(AGENT), [done(1)]);
    assert!(shows(&mut s, OTHER, "hi"), "it is back");
    assert_eq!(s.wire.state.line_on(ClientId(5)), None, "it came later");
}

#[test]
fn a_confirmed_request_the_policy_now_denies_reaches_no_client() {
    for (request, kind) in [(say_hi(), "client.message"), (detach(), "client.detach")] {
        let mut s = asking(request, PERSON);
        left(&mut s, OTHER, LEAVE[0]);
        s.reload(&format!("deny = [\"{kind}\"]"));
        s.answer(PERSON, b"y");
        let deny =
            format!("{kind} denied: agents may not run this command: denied in [agents] deny");
        assert_eq!(s.replies(AGENT), [denied(1, &deny)]);
        assert_eq!(s.wire.state.notices_on(ClientId(PERSON)), [""; 0]);
        assert_eq!(s.wire.shown(PERSON).1, None, "{kind}");
    }
}

/// Agent 0's request to detach client `n`, which went as `result`, once.
fn detached(n: u64, result: EntryResult) -> (AgentEvent, u64) {
    let event = AgentEvent::Command {
        kind: CommandKind::DetachClient,
        target: Some(CommandTarget::Client(ClientId(n))),
        result,
    };
    (event, 1)
}

#[test]
fn a_request_for_several_clients_is_one_entry_until_it_runs() {
    for yes in [true, false] {
        let mut s = asking(detach(), PERSON);
        let waiting = EntryResult::Waiting { prompt: 0 };
        assert_eq!(s.events(), [detached(PERSON, waiting)]);
        s.answer(PERSON, if yes { b"y" } else { b"n" });
        if yes {
            let confirmed = [PERSON, OTHER].map(|n| detached(n, EntryResult::Confirmed));
            assert_eq!(s.events(), confirmed);
        } else {
            assert_eq!(s.events(), [detached(PERSON, EntryResult::Refused)]);
        }
    }
}

#[test]
fn a_confirmed_request_that_reaches_no_client_failed() {
    let s = allowed_after_both_left(detach());
    assert_eq!(s.events(), [detached(PERSON, EntryResult::Failed)]);
}
