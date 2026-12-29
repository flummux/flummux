//! What the history keeps of an agent's command the person is asked about:
//! one entry, which waits and is then replaced by how it ended.

use super::*;
use crate::command::{Actor, CaptureRange, Command, CommandError, CommandKind, CommandTarget};
use crate::state::AgentEvent::{Command as Ran, Left};
use crate::testing::capture_info;

/// Agent 0's request to kill `%0`, which went as `result`, once.
fn killed(result: EntryResult) -> (AgentEvent, u64) {
    let event = Ran {
        kind: CommandKind::KillPane,
        target: Some(CommandTarget::Pane(PANE)),
        result,
    };
    (event, 1)
}

/// A kill of `%0` whose confirmation went away as `how`.
fn ended(how: &str) -> (AgentEvent, u64) {
    killed(EntryResult::Ended(how.to_owned()))
}

/// Asserts that agent 0's events are kills of `%0`, denied as each of
/// `texts` tells the agent, and no more.
#[track_caller]
fn assert_denied(s: &Scene, texts: &[&str]) {
    let events = s.events();
    assert_eq!(events.len(), texts.len(), "{events:?}");
    for (event, text) in events.into_iter().zip(texts) {
        let (
            Ran {
                result: EntryResult::Denied(denial),
                ..
            },
            1,
        ) = &event
        else {
            panic!("not denied once: {event:?}");
        };
        let denial = *denial;
        assert_eq!(event, killed(EntryResult::Denied(denial)));
        assert_eq!(CommandError::Denied(denial).to_string(), *text);
    }
}

#[test]
fn a_confirmed_command_is_one_entry() {
    let mut s = Scene::asking_to_kill_p0();
    assert_eq!(s.events(), [killed(EntryResult::Waiting { prompt: 0 })]);
    s.answer(PERSON, b"y");
    assert_eq!(s.events(), [killed(EntryResult::Confirmed)]);
}

#[test]
fn a_refused_command_is_one_entry() {
    for s in refused_each_way(Scene::asking_to_kill_p0) {
        assert_eq!(s.events(), [killed(EntryResult::Refused)]);
    }
}

#[test]
fn an_unanswered_confirmation_is_a_denial_with_its_reason() {
    assert_denied(&unasked().0, &[NO_CLIENT]);

    let mut late = Scene::asking_to_kill_p0();
    late.after(TIMEOUT);
    assert_denied(&late, &[TIMED_OUT]);

    let mut small = Scene::requesting_kill();
    small.wire.request(PERSON, ClientMessage::Resize(SIZE));
    small.send(AGENT, 1, kill(0));
    assert_denied(&small, &[NO_ROOM]);
}

#[test]
fn a_confirmation_denied_before_its_turn_leaves_nothing_waiting() {
    let mut s = Scene::asking_to_kill_p0();
    s.send(AGENT, 2, kill(0));
    let waiting = [0, 1].map(|prompt| killed(EntryResult::Waiting { prompt }));
    assert_eq!(s.events(), waiting);
    gone(&mut s, PERSON);
    assert_denied(&s, &[UNANSWERED, NO_CLIENT]);
}

/// Client `n`'s connection closes.
fn gone(s: &mut Scene, n: u64) {
    let client = ClientId(n);
    s.wire.state.handle(StateMsg::ClientGone { client });
}

#[test]
fn every_other_end_of_a_confirmation_is_one_entry() {
    let mut cancelled = Scene::asking_to_kill_p0();
    cancelled.send(AGENT, 2, AgentRequest::Cancel { id: 1 });
    assert_eq!(cancelled.events(), [ended("request cancelled")]);

    let mut left = Scene::asking_to_kill_p0();
    gone(&mut left, AGENT);
    assert_eq!(left.events(), [ended("connection gone"), (Left, 1)]);
    for entry in left.wire.state.agent_history.entries() {
        assert_eq!(entry.by.label, "test agent", "{entry:?}");
    }

    let mut closed = Scene::requesting_kill();
    closed.person_splits();
    closed.send(AGENT, 1, kill(0));
    let line = ["kill-pane", "-t", "%0"];
    closed.wire.command_line(OTHER, &line);
    assert_eq!(closed.events(), [ended("%0 closed")]);
}

#[test]
fn a_confirmed_command_that_does_not_run_says_so() {
    let mut s = Scene::asking_to_kill_p0();
    s.reload("deny = [\"pane.kill\"]");
    s.answer(PERSON, b"y");
    let deny = "pane.kill denied: agents may not run this command: denied in [agents] deny";
    assert_denied(&s, &[deny]);
}

#[test]
fn a_refusal_is_kept_though_its_waiting_entry_was_dropped() {
    let mut s = Scene::asking_to_kill_p0();
    let agent = Actor::Agent {
        id: AgentId(0),
        origin_pane: Some(PANE),
    };
    for n in 100..300 {
        let read = Command::CapturePane {
            pane: PaneId(n),
            range: CaptureRange::default(),
            escapes: false,
        };
        assert!(s.wire.state.dispatch(&agent, read).is_err());
    }
    let kept = |s: &Scene| s.wire.state.agent_history.events_of(Some(AgentId(0)));
    let waiting = killed(EntryResult::Waiting { prompt: 0 });
    assert!(!kept(&s).contains(&waiting));
    s.answer(PERSON, b"n");
    let kept = kept(&s);
    assert_eq!(kept.last(), Some(&killed(EntryResult::Refused)));
    assert_eq!(kept.len(), 200);
}

#[test]
fn asking_again_after_each_no_folds() {
    let mut s = Scene::asking_to_kill_p0();
    s.answer(PERSON, b"n");
    s.send(AGENT, 2, kill(0));
    s.answer(PERSON, b"n");
    let (refused, _) = killed(EntryResult::Refused);
    assert_eq!(s.events(), [(refused, 2)]);
}

/// The scene in which agent 0 asked to kill `%0` with no client attached to
/// ask, and the lines that logged how that ended.
fn unasked() -> (Scene, Vec<String>) {
    let mut s = Scene::requesting_kill();
    s.input(PERSON, b"\x02d");
    let lines = ended_lines(|| s.send(AGENT, 1, kill(0)));
    (s, lines)
}

/// The lines that `run` logs of confirmations that ended.
fn ended_lines(run: impl FnOnce()) -> Vec<String> {
    let ((), mut lines) = capture_info(run);
    lines.retain(|line| line.starts_with("confirmation ended"));
    lines
}

#[test]
fn a_confirmation_that_ends_is_logged_once() {
    let mut asked = Scene::asking_to_kill_p0();
    let refused = ended_lines(|| asked.answer(PERSON, b"n"));
    let line = "confirmation ended agent=agent 0 kinds=pane.kill client=client 1 how=answered n";
    assert_eq!(refused, [line]);

    let (_, unasked) = unasked();
    let line = "confirmation ended agent=agent 0 kinds=pane.kill \
                how=needs the user's confirmation, and no client is attached to ask";
    assert_eq!(unasked, [line]);
}
