//! What the history keeps of a question: that it was asked, and how it ended.

use super::withdraw::withdrawal;
use super::*;
use crate::command::CommandKind;
use crate::state::{AgentEvent, EntryResult};

/// Agent 0's request to ask a question, which went as `result`, once.
fn asked(result: EntryResult) -> (AgentEvent, u64) {
    let event = AgentEvent::Command {
        kind: CommandKind::PromptUser,
        target: None,
        result,
    };
    (event, 1)
}

/// A question of agent 0's that ended as `how`.
fn over(how: &str) -> (AgentEvent, u64) {
    let how = how.to_owned();
    (AgentEvent::QuestionEnded { how }, 1)
}

#[test]
fn a_question_and_its_end_are_two_entries() {
    let ways: [fn(&mut Scene); 4] = [
        |s| s.press(PERSON, &[b"2", b"\r"]),
        |s| s.dismiss(1),
        |s| s.send(AGENT, 2, withdrawal("a")),
        |s| s.disconnect(PERSON),
    ];
    let words = ["chosen", "dismissed", "withdrawn", "client gone"];
    for (end, how) in ways.into_iter().zip(words) {
        let mut s = Scene::questioned();
        assert_eq!(s.events(), [asked(EntryResult::Allowed)]);
        end(&mut s);
        assert_eq!(s.events(), [asked(EntryResult::Allowed), over(how)]);
    }
    let mut late = Scene::outside(ALLOW);
    late.send(AGENT, 1, timed("a"));
    late.after(LASTS);
    let timed_out = [asked(EntryResult::Allowed), over("timed out")];
    assert_eq!(late.events(), timed_out);
}

#[test]
fn a_question_over_before_it_waits_says_why() {
    let visible = "its pane is visible";
    let mut allowed = Scene::new(ALLOW);
    allowed.send(AGENT, 1, prompt("a"));
    let entries = [asked(EntryResult::Allowed), over(visible)];
    assert_eq!(allowed.events(), entries);
    let mut requested = Scene::new(REQUEST);
    requested.send(AGENT, 1, prompt("a"));
    assert_eq!(requested.events(), [over(visible)]);

    let mut alone = Scene::questioned();
    alone.detach_person();
    alone.send(AGENT, 2, prompt("b"));
    assert_eq!(alone.events().last(), Some(&over("no client attached")));
    let mut busy = Scene::questioned();
    busy.ask_to_the_limit();
    assert_eq!(busy.events().last(), Some(&over("too many questions")));
}

#[test]
fn a_question_the_person_is_asked_to_allow_has_one_entry_until_it_is_asked() {
    let asking = || {
        let mut s = Scene::outside(REQUEST);
        s.send(AGENT, 1, prompt("a"));
        assert_eq!(s.events(), [asked(EntryResult::Waiting { prompt: 0 })]);
        s
    };
    let mut refused = asking();
    refused.answer(PERSON, b"n");
    assert_eq!(refused.events(), [asked(EntryResult::Refused)]);

    let mut withdrawn = asking();
    withdrawn.send(AGENT, 2, withdrawal("a"));
    let ended = EntryResult::Ended("withdrawn".to_owned());
    assert_eq!(withdrawn.events(), [asked(ended)]);

    let mut allowed = asking();
    allowed.answer(PERSON, b"y");
    allowed.dismiss(1);
    let entries = [asked(EntryResult::Confirmed), over("dismissed")];
    assert_eq!(allowed.events(), entries);
}

#[test]
fn a_question_over_when_the_person_allows_it_says_why() {
    let mut s = Scene::asked_out_of_view(REQUEST);
    s.person_returns();
    s.answer(PERSON, b"y");
    let entries = [asked(EntryResult::Confirmed), over("its pane is visible")];
    assert_eq!(s.events(), entries);
}
