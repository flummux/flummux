//! The time a client is left alone after a question on its screen ended
//! without an answer.

use super::withdraw::withdrawal;
use super::*;

const NONE: [&str; 0] = [];

impl Scene {
    /// Asserts that `left` from now the person is asked `text`, by the
    /// deadline alone, and until then nothing.
    #[track_caller]
    fn assert_next_after(&mut self, left: Duration, text: &str) {
        self.after(Duration::ZERO);
        let due = self.wire.state.now() + left;
        assert_eq!(self.wire.state.next_deadline(), Some(due));
        self.after(left.saturating_sub(MS_1));
        assert_eq!(self.questions(PERSON), NONE);
        self.after(MS_1);
        assert_eq!(self.questions(PERSON), [text]);
    }
}

#[test]
fn an_agent_that_asks_and_withdraws_leaves_the_person_their_keys() {
    const PART: Duration = Duration::from_millis(300);
    let mut s = Scene::outside(ALLOW);
    let mut reached = 0;
    for round in 0..100 {
        s.send(AGENT, 2 * round, prompt("a"));
        s.after(PART);
        s.send(AGENT, 2 * round + 1, withdrawal("a"));
        s.after(PART);
        s.input(PERSON, b"x");
        reached += s.typed().len();
    }
    assert!(reached > 75, "{reached} of 100 keys");
}

#[test]
fn a_person_can_detach_between_the_questions_of_an_agent() {
    let mut s = Scene::questioned();
    s.send(AGENT, 2, withdrawal("a"));
    s.send(AGENT, 3, prompt("b"));
    s.answer(PERSON, b"ls\r");
    assert_eq!(s.typed(), b"ls\r");
    s.input(PERSON, b"\x02d");
    let (_, detached) = s.wire.shown(PERSON);
    assert!(detached.is_some());
}

/// A way for the question of request 1, `a`, to end without an answer.
type End = fn(&mut Scene);

#[test]
fn a_question_not_answered_leaves_a_gap_however_it_ended() {
    let ways: [(&str, End); 6] = [
        ("dismissed", |s| s.press(PERSON, &[b"\x07"])),
        ("timed out", |s| s.after(LASTS)),
        ("withdrawn", |s| s.send(AGENT, 2, withdrawal("a"))),
        ("cancelled", |s| {
            s.send(AGENT, 2, AgentRequest::Cancel { id: 1 });
        }),
        ("reloaded", |s| {
            s.reload("");
            s.reload(ALLOW);
        }),
        ("too small", |s| {
            for size in [Size::new(12, 3), Size::new(80, 24)] {
                s.wire.request(PERSON, ClientMessage::Resize(size));
            }
        }),
    ];
    for (way, end) in ways {
        let mut s = Scene::outside(ALLOW);
        s.send(AGENT, 1, timed("a"));
        end(&mut s);
        s.after(Duration::ZERO);
        assert_eq!(s.questions(PERSON), NONE, "{way}");
        let gap_ends = Some(s.wire.state.now() + QUESTION_GAP);
        assert_ne!(s.wire.state.next_deadline(), gap_ends, "{way}: none waits");
        s.send(AGENT, 3, prompt("b"));
        s.assert_next_after(QUESTION_GAP, "b?");
    }
}

#[test]
fn a_question_that_waited_out_the_gap_has_all_its_time() {
    let mut s = Scene::questioned();
    s.send(AGENT, 2, timed("b"));
    s.dismiss(1);
    s.assert_next_after(QUESTION_GAP, "b?");
    s.after(LASTS.saturating_sub(MS_1));
    s.assert_shows(&["b?"]);
    s.after(MS_1);
    s.assert_over(&[ended(2, PromptEnd::Timeout)]);
}

#[test]
fn after_an_answer_the_next_question_shows_at_once() {
    let mut s = Scene::questioned_twice();
    s.press(PERSON, &[b"1", b"\r"]);
    assert_eq!(s.replies(AGENT), [answered(1, &[0], None)]);
    s.assert_shows(&["b?"]);
}

#[test]
fn the_gap_holds_for_every_agent() {
    let mut s = Scene::questioned();
    s.second_agent();
    s.dismiss(1);
    s.send(SECOND_AGENT, 1, prompt("c"));
    s.assert_next_after(QUESTION_GAP, "c?");
}

#[test]
fn an_agent_that_connects_again_waits_out_the_gap() {
    let mut s = Scene::questioned();
    s.disconnect(AGENT);
    s.second_agent();
    s.send(SECOND_AGENT, 1, prompt("a"));
    s.assert_next_after(QUESTION_GAP, "a?");
}

#[test]
fn detaching_a_client_does_not_shorten_its_gap() {
    let mut dismissed = Scene::questioned();
    dismissed.dismiss(1);
    let mut detached = Scene::questioned();
    for s in [&mut dismissed, &mut detached] {
        s.detach_person();
        let attach = attach_session("w", Size::new(80, 24));
        s.wire.request(PERSON, attach);
        s.send(AGENT, 2, prompt("b"));
        s.assert_next_after(QUESTION_GAP, "b?");
    }
}

#[test]
fn a_client_without_a_gap_is_asked_at_once_when_it_comes_into_use() {
    let mut s = Scene::questioned_twice();
    s.dismiss(1);
    s.assert_shows(&[]);
    s.other_in_its_own_session();
    assert_eq!(s.questions(OTHER), ["b?"]);
    s.chooses_first(OTHER, 2);
}

/// The ways to end the question `id` of request `n` that waits.
const TAKE_BACK: [fn(&mut Scene, u64, &str); 2] = [
    |s, _, id| s.send(AGENT, 90, withdrawal(id)),
    |s, n, _| s.send(AGENT, 90, AgentRequest::Cancel { id: n }),
];

#[test]
fn a_question_that_never_showed_starts_no_gap() {
    for take_back in TAKE_BACK {
        let mut s = Scene::questioned_twice();
        s.send(AGENT, 3, prompt("c"));
        take_back(&mut s, 2, "b");
        s.press(PERSON, &[b"1", b"\r"]);
        assert_eq!(s.questions(PERSON), ["c?"]);
    }
}

#[test]
fn a_question_that_never_showed_leaves_the_gap_as_it_is() {
    const PART: Duration = Duration::from_secs(3);
    for take_back in TAKE_BACK {
        let mut s = Scene::questioned_twice();
        s.send(AGENT, 3, prompt("c"));
        s.dismiss(1);
        s.after(PART);
        take_back(&mut s, 2, "b");
        assert_eq!(s.questions(PERSON), NONE);
        s.assert_next_after(QUESTION_GAP.saturating_sub(PART), "c?");
    }
}

#[test]
fn questions_in_the_gap_count_as_unfinished() {
    let mut s = Scene::questioned();
    s.dismiss(1);
    for (id, name) in [(2, "b"), (3, "c"), (4, "d"), (5, "e")] {
        s.send(AGENT, id, prompt(name));
    }
    s.assert_shows(&[]);
    s.send(AGENT, 6, prompt("f"));
    assert_eq!(s.replies(AGENT), [ended(6, PromptEnd::TooMany)]);
}
