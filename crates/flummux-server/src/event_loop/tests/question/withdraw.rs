//! An agent taking its question back.

use super::*;

/// The request to withdraw question `id`.
pub(super) fn withdrawal(id: &str) -> AgentRequest {
    AgentRequest::WithdrawPrompt { id: id.to_owned() }
}

/// The scene under the `[agents]` lines `agents` in which agent 0 withdrew
/// the question `a` with request 1 before it asked it with request 2.
fn withdrawn_beforehand(agents: &str) -> Scene {
    let mut s = Scene::new(agents);
    s.send(AGENT, 1, withdrawal("a"));
    s.send(AGENT, 2, prompt("a"));
    s
}

#[test]
fn a_shown_question_is_withdrawn() {
    let mut s = Scene::questioned();
    s.press(PERSON, &[b"2"]);
    s.send(AGENT, 2, withdrawal("a"));
    s.input(PERSON, b"\r");
    s.assert_over(&[ended(1, PromptEnd::Withdrawn), done(2)]);
    assert_eq!(s.typed(), b"", "the Enter meant for it goes nowhere");
}

#[test]
fn a_withdrawal_that_comes_as_the_time_runs_out_is_the_one_end() {
    let mut s = Scene::new(ALLOW);
    s.send(AGENT, 1, timed("a"));
    s.wire.clock.advance(LASTS);
    assert!(s.wire.state.deadline_due());
    s.send(AGENT, 2, withdrawal("a"));
    s.after(Duration::ZERO);
    s.assert_over(&[ended(1, PromptEnd::Withdrawn), done(2)]);
}

#[test]
fn a_waiting_question_is_withdrawn_and_never_shows() {
    let mut s = Scene::questioned_twice();
    s.send(AGENT, 3, withdrawal("b"));
    assert_eq!(s.replies(AGENT), [ended(2, PromptEnd::Withdrawn), done(3)]);
    s.assert_shows(&["a?"]);
    s.dismiss(1);
    s.assert_over(&[]);
}

#[test]
fn withdrawing_an_ended_question_succeeds() {
    let mut s = Scene::questioned();
    s.dismiss(1);
    s.send(AGENT, 2, withdrawal("a"));
    s.assert_over(&[done(2)]);
}

#[test]
fn a_question_withdrawn_beforehand_never_shows_nor_is_asked_about() {
    for agents in [ALLOW, REQUEST] {
        let mut s = withdrawn_beforehand(agents);
        s.assert_over(&[done(1), ended(2, PromptEnd::Withdrawn)]);
        s.send(AGENT, 3, prompt("a"));
        assert_eq!(s.replies(AGENT), [], "the id is forgotten");
        let shown = [s.questions(PERSON), s.prompts(PERSON)].concat();
        let asked = if agents == ALLOW {
            "a?".to_owned()
        } else {
            may_it_ask_a()
        };
        assert_eq!(shown, [asked]);
    }
}

#[test]
fn only_the_last_32_ids_are_remembered() {
    let mut s = Scene::new(ALLOW);
    for n in 0..=32 {
        s.send(AGENT, n, withdrawal(&format!("q{n}")));
        s.send(AGENT, n, withdrawal("q1"));
    }
    s.replies(AGENT);
    s.send(AGENT, 40, prompt("q2"));
    assert_eq!(s.replies(AGENT), [ended(40, PromptEnd::Withdrawn)]);
    s.send(AGENT, 41, prompt("q0"));
    s.assert_shows(&["q0?"]);
}

#[test]
fn another_agents_question_is_left_alone() {
    let mut s = Scene::questioned();
    s.second_agent();
    s.send(SECOND_AGENT, 1, withdrawal("a"));
    assert_eq!(s.replies(SECOND_AGENT), [done(1)], "as for any id");
    s.assert_shows(&["a?"]);
    s.press(PERSON, &[b"1", b"\r"]);
    s.assert_over(&[answered(1, &[0], None)]);
}

#[test]
fn a_question_still_being_confirmed_is_withdrawn() {
    let mut s = Scene::new(REQUEST);
    s.second_agent();
    s.send(AGENT, 1, prompt("a"));
    s.send(SECOND_AGENT, 1, prompt("a"));
    s.send(AGENT, 2, withdrawal("a"));
    assert_eq!(s.replies(AGENT), [ended(1, PromptEnd::Withdrawn), done(2)]);
    let action = "prompt-user \"a?\", to choose from \"red\", \"green\", \"blue\"";
    assert_eq!(s.prompts(PERSON), [confirming(action, 1)], "the other's");
    s.send(AGENT, 3, prompt("a"));
    assert_eq!(s.replies(AGENT), [], "the id is not remembered");
}

#[test]
fn a_denied_agent_does_not_learn_that_its_question_was_withdrawn() {
    let mut s = withdrawn_beforehand("");
    let denial = "client.prompt denied: agents may not ask a person questions unless allowed in \
                  [agents] allow";
    s.assert_over(&[done(1), denied(2, denial)]);
}

#[test]
fn a_withdrawal_needs_a_valid_id_and_no_permission() {
    let mut s = Scene::new("");
    s.send(AGENT, 1, withdrawal("a"));
    s.send(AGENT, 2, withdrawal(&"x".repeat(65)));
    let invalid = "id must be 1 to 64 bytes with no hidden characters";
    s.assert_over(&[done(1), denied(2, invalid)]);
}

#[test]
fn a_withdrawal_runs_with_the_most_requests_waiting() {
    let mut s = Scene::new("allow = [\"client.prompt\", \"pane.read\"]");
    s.send(AGENT, 1, prompt("a"));
    for id in 2..=32 {
        let wait = AgentRequest::WaitPane {
            pane: Some(0),
            pattern: None,
            quiet_ms: None,
            until_exit: false,
            timeout_ms: 1_000,
            after: None,
        };
        s.send(AGENT, id, wait);
    }
    s.send(AGENT, 33, AgentRequest::ListSessions);
    let refused = s.replies(AGENT);
    assert!(matches!(&refused[..], [(33, Err(_))]), "{refused:?}");
    s.send(AGENT, 34, withdrawal("a"));
    assert_eq!(s.replies(AGENT), [ended(1, PromptEnd::Withdrawn), done(34)]);
}
