//! What the history keeps of a question: that it was asked, and how it ended.

use flummux_protocol::KeyInput;

use super::withdraw::{withdrawal, withdrawn_beforehand};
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

    let withdrawn = withdrawn_beforehand(ALLOW);
    let entries = [asked(EntryResult::Allowed), over("withdrawn")];
    assert_eq!(withdrawn.events(), entries);
    let mut long = Scene::outside(ALLOW);
    let asks = Ask {
        text: "x".repeat(2_001),
        ..Ask::new("a")
    };
    long.send(AGENT, 1, asks.request());
    let entries = [asked(EntryResult::Allowed), over("too long")];
    assert_eq!(long.events(), entries);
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

/// What stands for everything an agent sends and a person answers.
const SECRET: &str = "hunter2";

/// Requests with [`SECRET`] in every text they take: ones that write a
/// buffer, name a buffer there is none of, show a message and set an option.
fn secret_requests() -> [AgentRequest; 5] {
    let text = || SECRET.to_owned();
    let no_buffer = || Some(format!("{SECRET}-none"));
    [
        AgentRequest::SetBuffer {
            name: Some(format!("{SECRET}-name")),
            text: text(),
            append: false,
            clipboard: false,
        },
        AgentRequest::RenameBuffer {
            name: no_buffer(),
            new_name: text(),
        },
        AgentRequest::DeleteBuffer { name: no_buffer() },
        AgentRequest::DisplayMessage {
            session: Some(0),
            text: text(),
            kind: None,
            position: None,
            display_time_ms: None,
        },
        AgentRequest::SetOption {
            session: Some(0),
            name: "@x".to_owned(),
            value: Some(text()),
        },
    ]
}

/// The question [`SECRET`], which says and offers nothing else and takes
/// text.
fn secret_question() -> AgentRequest {
    let text = || SECRET.to_owned();
    Ask {
        title: Some(text()),
        text: text(),
        labels: vec![text()],
        description: Some(text()),
        allow_text: true,
        ..Ask::new(SECRET)
    }
    .request()
}

#[test]
fn no_entry_holds_what_an_agent_sent_or_a_person_answered() {
    let mut s = Scene::outside(
        "input = \"confirm\"\n\
         allow = [\"client.prompt\", \"client.message\", \"buffer.write\", \"session.option\"]",
    );
    for (id, answer) in [(1, b"y"), (2, b"n")] {
        let keys = vec![KeyInput::Text(SECRET.to_owned())];
        s.send(
            AGENT,
            id,
            AgentRequest::SendKeys {
                pane: Some(0),
                keys,
            },
        );
        s.answer(PERSON, answer);
    }
    assert_eq!(s.typed(), SECRET.as_bytes(), "typed once");
    s.replies(AGENT);
    for (id, request) in (3..).zip(secret_requests()) {
        s.send(AGENT, id, request);
    }
    let replies = s.replies(AGENT);
    let unknown = format!("unknown buffer: {SECRET}-none");
    assert_eq!(replies[1], denied(4, &unknown), "the error quotes the name");
    s.send(AGENT, 8, secret_question());
    s.press(PERSON, &[b"\x1b[A", SECRET.as_bytes(), b"\r"]);
    s.assert_over(&[answered(8, &[], Some(SECRET))]);

    let history = &s.wire.state.agent_history;
    let kinds: BTreeSet<String> = history
        .entries()
        .filter_map(|entry| match &entry.event {
            AgentEvent::Command { kind, .. } => Some(kind.to_string()),
            _ => None,
        })
        .collect();
    let expected = [
        "buffer.write",
        "client.message",
        "client.prompt",
        "pane.input",
        "session.option",
    ];
    assert_eq!(kinds, BTreeSet::from(expected.map(str::to_owned)));
    let kept = format!("{history:?}");
    let as_bytes = format!("{:?}", SECRET.as_bytes());
    for secret in [SECRET, as_bytes.trim_matches(['[', ']'])] {
        assert!(!kept.contains(secret), "{kept}");
    }
}
