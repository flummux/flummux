//! A question that outlives the call that asked it: `wait`, `await-prompt`
//! and the time a question is kept with no call waiting for it.

use super::withdraw::withdrawal;
use super::*;
use crate::state::ORPHAN_LIMIT;

/// How long the calls of these tests wait, in milliseconds.
const WAIT_MS: u64 = 2_000;
/// [`WAIT_MS`].
const WAIT: Duration = Duration::from_millis(WAIT_MS);
const NONE: [(u64, Result<AgentReply, String>); 0] = [];
const DENIED: &str = "client.prompt denied: agents may not ask a person questions unless allowed \
                      in [agents] allow";

/// [`Ask::new`] of `id`, whose call waits for [`WAIT`].
fn asks(id: &str) -> Ask {
    Ask {
        wait_ms: Some(WAIT_MS),
        ..Ask::new(id)
    }
}

/// The request to wait [`WAIT`] for question `id`.
fn awaiting(id: &str) -> AgentRequest {
    awaiting_for(id, WAIT_MS)
}

/// The request to wait `wait_ms` for question `id`.
fn awaiting_for(id: &str, wait_ms: u64) -> AgentRequest {
    AgentRequest::AwaitPrompt {
        id: id.to_owned(),
        wait_ms,
    }
}

/// Request `id` answered that its question has not ended.
fn pending(id: u64) -> (u64, Result<AgentReply, String>) {
    ended(id, PromptEnd::Pending)
}

/// Request `id` refused, as the agent has no question `question`.
fn unknown(id: u64, question: &str) -> (u64, Result<AgentReply, String>) {
    let why = format!(
        "no question {question:?} to wait for: it was never asked on this connection, was \
         withdrawn, or its result was already given or dropped"
    );
    denied(id, &why)
}

/// Request `id` refused, as another call waits for `question`.
fn awaited_already(id: u64, question: &str) -> (u64, Result<AgentReply, String>) {
    let why = format!("another call already waits for question {question:?}");
    denied(id, &why)
}

impl Scene {
    /// The scene under the `[agents]` lines `agents` with agent 0's request
    /// 1, which asks `a`, answered that it is pending.
    fn left_pending(agents: &str) -> Scene {
        let mut s = Scene::outside(agents);
        s.send(AGENT, 1, asks("a").request());
        s.after(WAIT);
        assert_eq!(s.replies(AGENT), [pending(1)]);
        s
    }

    /// Asks `b` with agent 0's request 2 and asserts that it is answered
    /// pending.
    #[track_caller]
    fn leave_b_pending(&mut self) {
        self.send(AGENT, 2, asks("b").request());
        self.after(WAIT);
        assert_eq!(self.replies(AGENT), [pending(2)]);
    }

    /// [`Scene::left_pending`] with `a` answered `red` while no call waits.
    fn answered_between_calls() -> Scene {
        let mut s = Scene::left_pending(ALLOW);
        s.answer_red();
        s.assert_over(&[]);
        s
    }

    /// Asserts that agent 0 has no question `a`, nor a result of it, and that
    /// it may ask one: its id was not remembered as withdrawn.
    #[track_caller]
    fn assert_free(&mut self) {
        self.assert_awaited(50, "a", unknown(50, "a"));
        self.send(AGENT, 51, prompt("a"));
        assert_eq!(self.replies(AGENT), NONE);
    }

    /// Asserts that `a` stays on the person's screen for [`ORPHAN_LIMIT`] from
    /// now, and that nothing is left then.
    #[track_caller]
    fn assert_lasts_without_a_call(&mut self) {
        self.after(ORPHAN_LIMIT.saturating_sub(MS_1));
        self.assert_shows(&["a?"]);
        self.after(MS_1);
        self.assert_over(&[]);
    }

    /// Asserts that the server wakes by itself in [`MS_1`].
    #[track_caller]
    fn assert_due_in_a_moment(&self) {
        let due = self.wire.state.now() + MS_1;
        assert_eq!(self.wire.state.next_deadline(), Some(due));
    }

    /// Has the person choose the first option of the question they see.
    fn answer_red(&mut self) {
        self.press(PERSON, &[b"1", b"\r"]);
    }

    /// Sends agent 0's request `id` for question `question` and asserts that
    /// it is answered at once with `reply` alone.
    #[track_caller]
    fn assert_awaited(
        &mut self,
        id: u64,
        question: &str,
        reply: (u64, Result<AgentReply, String>),
    ) {
        self.send(AGENT, id, awaiting(question));
        assert_eq!(self.replies(AGENT), [reply]);
    }
}

#[test]
fn a_wait_that_runs_out_leaves_the_question_as_it_was() {
    let mut s = Scene::outside(ALLOW);
    let typed = Ask {
        labels: Vec::new(),
        ..asks("a")
    };
    s.send(AGENT, 1, typed.request());
    s.press(PERSON, &[b"ye"]);
    s.after(WAIT.saturating_sub(ANSWER_GUARD + MS_1));
    s.assert_shows(&["a?"]);
    s.assert_due_in_a_moment();
    s.after(MS_1);
    assert_eq!(s.replies(AGENT), [pending(1)]);
    s.assert_shows(&["a?"]);
    s.send(AGENT, 2, awaiting("a"));
    s.input(PERSON, b"s");
    s.input(PERSON, b"\r");
    s.assert_over(&[answered(2, &[], Some("yes"))]);
}

#[test]
fn a_wait_counts_from_the_call_also_in_the_queue_and_at_the_permission() {
    let mut s = Scene::questioned();
    s.leave_b_pending();
    s.answer_red();
    assert_eq!(s.replies(AGENT), [answered(1, &[0], None)]);
    s.assert_shows(&["b?"]);

    let mut s = Scene::left_pending(REQUEST);
    assert_eq!(s.prompts(PERSON), [may_it_ask_a()], "still asked");
    s.answer(PERSON, b"y");
    s.assert_shows(&["a?"]);
    s.send(AGENT, 2, awaiting("a"));
    s.answer_red();
    s.assert_over(&[answered(2, &[0], None)]);
}

#[test]
fn without_a_wait_a_call_waits_as_long_as_the_question() {
    let mut s = Scene::questioned();
    s.after(Duration::from_secs(48 * 3_600));
    s.assert_shows(&["a?"]);
}

#[test]
fn an_answer_goes_to_the_call_that_waits_and_only_once() {
    let mut s = Scene::left_pending(ALLOW);
    for id in 2..4 {
        s.send(AGENT, id, awaiting("a"));
        s.after(WAIT);
        assert_eq!(s.replies(AGENT), [pending(id)]);
    }
    s.send(AGENT, 4, awaiting("a"));
    s.answer_red();
    s.assert_over(&[answered(4, &[0], None)]);
    s.assert_awaited(5, "a", unknown(5, "a"));
}

#[test]
fn a_result_between_two_calls_is_kept_for_the_next_and_given_once() {
    let mut s = Scene::answered_between_calls();
    s.assert_awaited(2, "a", answered(2, &[0], None));
    s.assert_free();
}

#[test]
fn every_end_between_two_calls_is_kept() {
    let dismissed: fn(&mut Scene) = |s| s.press(PERSON, &[b"\x07"]);
    let ways = [
        (dismissed, PromptEnd::Dismissed),
        (Scene::detach_person, PromptEnd::ClientGone),
        (
            |s| {
                let tiny = Size::new(12, 3);
                s.wire.request(PERSON, ClientMessage::Resize(tiny));
            },
            PromptEnd::CannotShow,
        ),
    ];
    for (end, expected) in ways {
        let mut s = Scene::left_pending(ALLOW);
        end(&mut s);
        s.assert_over(&[]);
        s.assert_awaited(2, "a", ended(2, expected));
    }
    let mut s = Scene::questioned();
    s.send(AGENT, 2, asks("b").request());
    s.after(WAIT);
    s.detach_person();
    let gone = ended(1, PromptEnd::ClientGone);
    assert_eq!(s.replies(AGENT), [pending(2), gone]);
    s.assert_awaited(3, "b", ended(3, PromptEnd::NoClient));
}

#[test]
fn a_pane_that_comes_into_view_between_two_calls_is_told_to_the_next() {
    let mut s = Scene::asked_out_of_view(ALLOW);
    s.leave_b_pending();
    s.person_returns();
    s.answer_red();
    s.assert_over(&[answered(1, &[0], None)]);
    s.assert_awaited(3, "b", ended(3, PromptEnd::PaneVisible));
    s.assert_awaited(4, "b", unknown(4, "b"));
}

#[test]
fn a_question_has_one_call_at_a_time() {
    let mut s = Scene::questioned();
    s.send(AGENT, 2, awaiting("a"));
    assert_eq!(s.replies(AGENT), [awaited_already(2, "a")]);
    s.answer_red();
    s.assert_over(&[answered(1, &[0], None)]);

    let mut s = Scene::left_pending(ALLOW);
    s.send(AGENT, 2, awaiting("a"));
    s.assert_awaited(3, "a", awaited_already(3, "a"));
    s.answer_red();
    s.assert_over(&[answered(2, &[0], None)]);
}

#[test]
fn a_question_no_call_waits_for_is_taken_down_and_leaves_a_gap() {
    let mut s = Scene::left_pending(ALLOW);
    s.send(AGENT, 2, prompt("b"));
    s.after(ORPHAN_LIMIT.saturating_sub(MS_1));
    s.assert_shows(&["a?"]);
    s.assert_due_in_a_moment();
    s.after(MS_1);
    s.assert_shows(&[]);
    s.after(QUESTION_GAP.saturating_sub(MS_1));
    s.assert_shows(&[]);
    s.after(MS_1);
    s.assert_shows(&["b?"]);
    s.assert_free();
}

#[test]
fn a_question_taken_down_before_it_showed_leaves_no_gap() {
    let mut s = Scene::questioned();
    s.send(AGENT, 2, asks("b").request());
    s.send(AGENT, 3, prompt("c"));
    s.after(WAIT);
    assert_eq!(s.replies(AGENT), [pending(2)]);
    s.after(ORPHAN_LIMIT);
    s.assert_awaited(4, "b", unknown(4, "b"));
    s.answer_red();
    assert_eq!(s.replies(AGENT), [answered(1, &[0], None)]);
    s.assert_shows(&["c?"]);
}

#[test]
fn a_permission_no_call_waits_for_is_taken_down() {
    let mut s = Scene::outside(&format!("{REQUEST}\nconfirm-timeout = 300000"));
    s.send(AGENT, 1, asks("a").request());
    s.after(WAIT);
    assert_eq!(s.replies(AGENT), [pending(1)]);
    s.after(ORPHAN_LIMIT.saturating_sub(MS_1));
    assert_eq!(s.prompts(PERSON).len(), 1);
    s.after(MS_1);
    s.assert_over(&[]);
    s.assert_awaited(2, "a", unknown(2, "a"));
}

#[test]
fn a_kept_result_lasts_for_what_is_left_of_the_time() {
    let left = ORPHAN_LIMIT.saturating_sub(ANSWER_GUARD);
    let mut s = Scene::answered_between_calls();
    s.after(left.saturating_sub(MS_1));
    s.assert_awaited(2, "a", answered(2, &[0], None));
    let mut s = Scene::answered_between_calls();
    s.after(left.saturating_sub(MS_1));
    s.assert_due_in_a_moment();
    s.after(MS_1);
    s.assert_awaited(2, "a", unknown(2, "a"));
}

#[test]
fn a_call_that_waits_stops_the_time_and_its_end_starts_it_afresh() {
    let mut s = Scene::left_pending(ALLOW);
    s.after(ORPHAN_LIMIT.saturating_sub(MS_1));
    let long = ORPHAN_LIMIT + ORPHAN_LIMIT;
    let ms = u64::try_from(long.as_millis()).unwrap();
    s.send(AGENT, 2, awaiting_for("a", ms));
    s.after(long.saturating_sub(MS_1));
    s.assert_shows(&["a?"]);
    s.after(MS_1);
    assert_eq!(s.replies(AGENT), [pending(2)]);
    s.assert_lasts_without_a_call();
}

#[test]
fn cancelling_the_call_that_asked_ends_the_question() {
    for agents in [ALLOW, REQUEST] {
        let mut s = Scene::outside(agents);
        s.send(AGENT, 1, asks("a").request());
        s.send(AGENT, 2, AgentRequest::Cancel { id: 1 });
        s.assert_over(&[denied(1, "request cancelled"), done(2)]);
        s.assert_awaited(3, "a", unknown(3, "a"));
    }
}

#[test]
fn cancelling_a_call_that_awaits_leaves_the_question_for_the_time() {
    let mut s = Scene::left_pending(ALLOW);
    s.send(AGENT, 2, awaiting("a"));
    s.after(MS_1);
    s.send(AGENT, 3, AgentRequest::Cancel { id: 2 });
    assert_eq!(s.replies(AGENT), [denied(2, "request cancelled"), done(3)]);
    s.assert_lasts_without_a_call();
}

#[test]
fn a_withdrawal_ends_a_question_with_or_without_a_call() {
    let mut s = Scene::left_pending(ALLOW);
    s.send(AGENT, 2, awaiting("a"));
    s.send(AGENT, 3, withdrawal("a"));
    s.assert_over(&[ended(2, PromptEnd::Withdrawn), done(3)]);
    for agents in [ALLOW, REQUEST] {
        let mut s = Scene::left_pending(agents);
        s.send(AGENT, 2, withdrawal("a"));
        s.assert_over(&[done(2)]);
        s.assert_free();
    }
}

#[test]
fn a_withdrawal_drops_a_kept_result() {
    let mut s = Scene::answered_between_calls();
    s.send(AGENT, 2, withdrawal("a"));
    s.assert_over(&[done(2)]);
    s.assert_free();
}

#[test]
fn an_id_whose_result_is_kept_is_in_use() {
    let mut s = Scene::answered_between_calls();
    s.send(AGENT, 2, prompt("a"));
    let in_use = "id \"a\" is still in use by another of your questions";
    s.assert_over(&[denied(2, in_use)]);
}

#[test]
fn an_open_question_counts_as_unfinished_and_a_kept_result_does_not() {
    let mut s = Scene::left_pending(ALLOW);
    s.ask_to_the_limit();
    s.answer_red();
    s.send(AGENT, 6, prompt("e"));
    assert_eq!(s.replies(AGENT), NONE);
}

#[test]
fn four_results_are_kept_and_the_oldest_goes_first() {
    let mut s = Scene::outside(ALLOW);
    let ids = ["a", "b", "c", "d", "e"];
    for (request, id) in (1..).zip(ids) {
        s.send(AGENT, request, asks(id).request());
        s.after(WAIT);
        assert_eq!(s.replies(AGENT), [pending(request)]);
        s.answer_red();
    }
    s.assert_awaited(6, "a", unknown(6, "a"));
    for (request, id) in (7..).zip(&ids[1..]) {
        s.assert_awaited(request, id, answered(request, &[0], None));
    }
}

#[test]
fn a_question_refused_at_once_drops_no_kept_result() {
    let mut s = Scene::outside(REQUEST);
    for (request, id) in (1..).zip(["a", "b", "c", "d"]) {
        s.send(AGENT, request, asks(id).request());
        s.after(WAIT);
        s.answer(PERSON, b"n");
        assert_eq!(s.replies(AGENT), [pending(request)]);
    }
    s.detach_person();
    s.send(AGENT, 5, asks("e").request());
    let nobody = "client.prompt denied: needs the user's confirmation, and no client is attached \
                  to ask";
    assert_eq!(s.replies(AGENT), [denied(5, nobody)]);
    let refused = denied(6, "client.prompt denied: the user refused it");
    s.assert_awaited(6, "a", refused);
}

#[test]
fn a_closed_connection_drops_its_questions_and_results() {
    let mut s = Scene::answered_between_calls();
    s.send(AGENT, 2, asks("b").request());
    s.after(WAIT);
    s.disconnect(AGENT);
    assert_eq!(s.questions(PERSON), [] as [&str; 0]);
    assert!(s.wire.state.questions.is_empty());
    let mut s = Scene::left_pending(REQUEST);
    s.disconnect(AGENT);
    assert_eq!(s.prompts(PERSON), [] as [&str; 0]);
    assert!(s.wire.state.questions.is_empty());
}

#[test]
fn a_reload_that_denies_keeps_the_error_for_the_next_call() {
    let mut s = Scene::left_pending(ALLOW);
    s.send(AGENT, 2, prompt("b"));
    s.reload("");
    s.assert_over(&[denied(2, DENIED)]);
    s.assert_awaited(3, "a", denied(3, DENIED));
    s.assert_awaited(4, "a", unknown(4, "a"));
}

#[test]
fn a_kept_result_outlives_a_reload_that_denies() {
    let mut s = Scene::answered_between_calls();
    s.reload("");
    s.assert_awaited(2, "a", answered(2, &[0], None));
}

#[test]
fn a_permission_refused_between_two_calls_is_kept() {
    let mut s = Scene::left_pending(REQUEST);
    s.answer(PERSON, b"n");
    s.assert_over(&[]);
    let refused = denied(2, "client.prompt denied: the user refused it");
    s.assert_awaited(2, "a", refused);
}

#[test]
fn an_awaited_question_still_being_allowed_answers_the_call() {
    let mut s = Scene::left_pending(REQUEST);
    s.send(AGENT, 2, awaiting("a"));
    s.answer(PERSON, b"n");
    s.assert_over(&[denied(2, "client.prompt denied: the user refused it")]);
}

#[test]
fn an_await_that_breaks_a_rule_is_refused_and_needs_no_permission() {
    let mut s = Scene::new("");
    s.assert_awaited(1, "a", unknown(1, "a"));
    let id = "id must be 1 to 64 bytes with no hidden characters";
    s.assert_awaited(2, "", denied(2, id));
    for (at, ms) in (3..).zip([999, 86_400_001]) {
        s.send(AGENT, at, awaiting_for("a", ms));
        let wait = format!("wait must be 1000 to 86400000 ms, not {ms}");
        assert_eq!(s.replies(AGENT), [denied(at, &wait)]);
        let asked = Ask {
            wait_ms: Some(ms),
            ..Ask::new("a")
        };
        s.send(AGENT, at, asked.request());
        assert_eq!(s.replies(AGENT), [denied(at, &wait)]);
    }
}

#[test]
fn a_question_of_another_agent_is_unknown() {
    let mut s = Scene::left_pending(ALLOW);
    s.second_agent();
    s.send(SECOND_AGENT, 1, awaiting("a"));
    assert_eq!(s.replies(SECOND_AGENT), [unknown(1, "a")]);
    s.answer_red();
    s.send(SECOND_AGENT, 2, awaiting("a"));
    assert_eq!(s.replies(SECOND_AGENT), [unknown(2, "a")]);
    s.assert_awaited(2, "a", answered(2, &[0], None));
}

/// A wait for `%0` that lasts longer than any test.
fn long_wait() -> AgentRequest {
    AgentRequest::WaitPane {
        pane: Some(0),
        pattern: None,
        quiet_ms: None,
        until_exit: false,
        timeout_ms: 600_000,
        after: None,
    }
}

#[test]
fn an_await_is_one_of_the_32_requests_that_may_wait() {
    let mut s = Scene::left_pending("allow = [\"client.prompt\", \"pane.read\"]");
    for id in 2..=32 {
        s.send(AGENT, id, long_wait());
    }
    assert_eq!(s.replies(AGENT), NONE);
    s.send(AGENT, 33, AgentRequest::ListSessions);
    let refused = s.replies(AGENT);
    let [(33, Err(full))] = &refused[..] else {
        panic!("a question left open counts: {refused:?}");
    };
    s.send(AGENT, 34, awaiting("a"));
    assert_eq!(s.replies(AGENT), NONE, "its question had its place");
    s.answer_red();
    assert_eq!(s.replies(AGENT), [answered(34, &[0], None)]);
    s.send(AGENT, 35, long_wait());
    s.assert_awaited(36, "a", denied(36, full));
}

#[test]
fn a_kept_result_is_given_also_when_32_requests_wait() {
    let mut s = Scene::left_pending("allow = [\"client.prompt\", \"pane.read\"]");
    s.answer_red();
    for id in 2..=33 {
        s.send(AGENT, id, long_wait());
    }
    assert_eq!(s.replies(AGENT), NONE, "a kept result takes no place");
    s.assert_awaited(34, "a", answered(34, &[0], None));
    s.send(AGENT, 35, long_wait());
    let refused = s.replies(AGENT);
    assert!(matches!(&refused[..], [(35, Err(_))]), "{refused:?}");
}

#[test]
fn a_wait_and_an_answer_in_one_turn_give_one_reply_and_lose_nothing() {
    for answer_first in [true, false] {
        let mut s = Scene::outside(ALLOW);
        s.send(AGENT, 1, asks("a").request());
        s.press(PERSON, &[b"1"]);
        s.wire.clock.advance(WAIT);
        assert!(s.wire.state.deadline_due());
        if answer_first {
            s.input(PERSON, b"\r");
            s.after(Duration::ZERO);
            s.assert_over(&[answered(1, &[0], None)]);
            s.assert_awaited(2, "a", unknown(2, "a"));
        } else {
            s.after(Duration::ZERO);
            s.input(PERSON, b"\r");
            s.assert_over(&[pending(1)]);
            s.assert_awaited(2, "a", answered(2, &[0], None));
        }
    }
}

#[test]
fn the_time_and_an_await_in_one_turn_give_one_reply() {
    let mut s = Scene::left_pending(ALLOW);
    s.wire.clock.advance(ORPHAN_LIMIT);
    s.send(AGENT, 2, awaiting("a"));
    s.after(Duration::ZERO);
    s.assert_shows(&["a?"]);
    s.answer_red();
    s.assert_over(&[answered(2, &[0], None)]);
    let mut s = Scene::left_pending(ALLOW);
    s.after(ORPHAN_LIMIT);
    s.assert_awaited(2, "a", unknown(2, "a"));

    let mut s = Scene::answered_between_calls();
    s.wire.clock.advance(ORPHAN_LIMIT);
    s.assert_awaited(2, "a", answered(2, &[0], None));
    s.after(Duration::ZERO);
    s.assert_over(&[]);
}

#[test]
fn a_timeout_with_no_call_is_kept_and_with_one_beats_the_wait() {
    let timed = |timeout_ms| Ask {
        timeout_ms: Some(timeout_ms),
        ..asks("a")
    };
    let mut s = Scene::outside(ALLOW);
    s.send(AGENT, 1, timed(LASTS_MS).request());
    s.after(WAIT);
    assert_eq!(s.replies(AGENT), [pending(1)]);
    s.after(LASTS.saturating_sub(WAIT));
    s.assert_over(&[]);
    s.assert_awaited(2, "a", ended(2, PromptEnd::Timeout));

    let mut s = Scene::outside(ALLOW);
    s.send(AGENT, 1, timed(WAIT_MS).request());
    s.after(WAIT);
    s.assert_over(&[ended(1, PromptEnd::Timeout)]);
    s.assert_awaited(2, "a", unknown(2, "a"));
}

#[test]
fn a_timeout_and_the_time_in_one_turn_leave_nothing() {
    let mut s = Scene::outside(ALLOW);
    let ms = u64::try_from((WAIT + ORPHAN_LIMIT).as_millis()).unwrap();
    let asked = Ask {
        timeout_ms: Some(ms),
        ..asks("a")
    };
    s.send(AGENT, 1, asked.request());
    s.after(WAIT);
    s.after(ORPHAN_LIMIT);
    s.assert_over(&[pending(1)]);
    s.assert_awaited(2, "a", unknown(2, "a"));
}

#[test]
fn a_stopping_server_answers_only_a_call_that_waits() {
    let mut s = Scene::left_pending(ALLOW);
    s.leave_b_pending();
    s.send(AGENT, 3, awaiting("b"));
    s.wire.state.handle(StateMsg::Shutdown);
    assert_eq!(s.replies(AGENT), [denied(3, "server exited")]);
}
