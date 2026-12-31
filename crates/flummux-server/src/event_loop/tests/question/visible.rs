//! Questions from a pane the person can see: no box shows, and the agent is
//! told to ask in its own session.

use super::withdraw::withdrawal;
use super::*;

/// [`ALLOW`], with a box that is up staying in view of its agent's pane.
const KEEP: &str = "allow = [\"client.prompt\"]\n[options.prompt]\nclose-question-in-view = false";

impl Scene {
    /// Has agent 0 ask `a` with request 1 and asserts that its box is up on
    /// the person's screen before and after the command line `line`.
    #[track_caller]
    fn asks_a_and_it_stays_through(&mut self, line: &[&str]) {
        self.send(AGENT, 1, prompt("a"));
        self.assert_shows(&["a?"]);
        self.wire.command_line(OTHER, line);
        self.assert_shows(&["a?"]);
    }

    /// Asserts that the command line `line`, which brings `%0` into view,
    /// ends agent 0's request 1, whose box is up.
    #[track_caller]
    fn assert_in_view_after(&mut self, line: &[&str]) {
        self.wire.command_line(OTHER, line);
        self.assert_over(&[ended(1, PromptEnd::PaneVisible)]);
    }
}

#[test]
fn a_question_from_a_pane_in_view_ends_at_once_and_nothing_shows() {
    for agents in [ALLOW, REQUEST, KEEP] {
        let mut s = Scene::new(agents);
        s.send(AGENT, 1, prompt("a"));
        s.assert_over(&[ended(1, PromptEnd::PaneVisible)]);
        s.input(PERSON, b"x");
        assert_eq!(s.typed(), b"x", "the person keeps their keys");
    }
}

#[test]
fn a_pane_is_in_view_by_where_it_is_now_and_what_is_zoomed() {
    let left: &[&str] = &["select-pane", "-L"];
    let zoom: &[&str] = &["resize-pane", "-Z"];
    let cases: [(&str, &[&[&str]], bool); 4] = [
        ("beside the active pane", &[], true),
        ("under another's zoom", &[zoom], false),
        ("zoomed itself", &[left, zoom], true),
        (
            "moved to another window",
            &[left, &["break-pane", "-d"]],
            false,
        ),
    ];
    for (place, lines, in_view) in cases {
        let mut s = Scene::new(ALLOW);
        s.input(PERSON, b"\x02%");
        s.wire.state.start_queued_panes();
        for line in lines {
            s.wire.command_line(OTHER, line);
        }
        s.send(AGENT, 1, prompt("a"));
        let told = s.replies(AGENT) == [ended(1, PromptEnd::PaneVisible)];
        assert_eq!(told, in_view, "{place}");
        assert_eq!(s.questions(PERSON).is_empty(), in_view, "{place}");
    }
}

#[test]
fn a_box_that_is_up_ends_when_its_pane_comes_into_view() {
    let mut s = Scene::asked_out_of_view(ALLOW);
    s.assert_shows(&["a?"]);
    s.assert_in_view_after(&["select-window", "-t", "w:0"]);
}

#[test]
fn a_box_that_is_up_stays_in_any_window_without_its_pane() {
    let mut s = Scene::new(ALLOW);
    s.person_leaves();
    s.person_leaves();
    s.asks_a_and_it_stays_through(&["select-window", "-t", "w:1"]);
    s.chooses_first(PERSON, 1);
}

#[test]
fn a_box_that_is_up_stays_while_a_zoom_hides_its_pane() {
    let mut s = Scene::new(ALLOW);
    s.input(PERSON, b"\x02%");
    s.wire.state.start_queued_panes();
    s.wire.command_line(OTHER, &["resize-pane", "-Z"]);
    s.person_leaves();
    s.asks_a_and_it_stays_through(&["select-window", "-t", "w:0"]);
    s.assert_in_view_after(&["resize-pane", "-Z"]);
}

#[test]
fn a_box_that_is_up_stays_in_view_of_its_pane_with_the_option_off() {
    let mut s = Scene::new(KEEP);
    s.person_leaves();
    s.asks_a_and_it_stays_through(&["select-window", "-t", "w:0"]);
    s.chooses_first(PERSON, 1);
}

#[test]
fn only_the_client_used_last_counts() {
    let mut s = Scene::new(ALLOW);
    s.other_in_its_own_session();
    s.send(AGENT, 1, prompt("a"));
    assert_eq!(s.questions(OTHER), ["a?"], "the person's screen shows %0");
    s.input(PERSON, b"x");
    s.send(AGENT, 2, prompt("b"));
    assert_eq!(s.replies(AGENT), [ended(2, PromptEnd::PaneVisible)]);
}

#[test]
fn with_nobody_attached_no_pane_is_visible() {
    let mut s = Scene::new(ALLOW);
    s.detach_person();
    s.send(AGENT, 1, prompt("a"));
    s.assert_over(&[ended(1, PromptEnd::NoClient)]);
}

#[test]
fn a_question_told_to_ask_there_is_over() {
    let mut s = Scene::new(ALLOW);
    s.send(AGENT, 1, prompt("a"));
    s.assert_over(&[ended(1, PromptEnd::PaneVisible)]);
    s.person_leaves();
    s.after(QUESTION_GAP);
    s.assert_over(&[]);
    s.send(AGENT, 2, prompt("a"));
    s.assert_shows(&["a?"]);
}

#[test]
fn a_pane_in_view_comes_after_a_withdrawal_and_before_the_limits() {
    let mut s = Scene::new(ALLOW);
    s.wire.hello(SECOND_AGENT, None);
    s.wire.queued(SECOND_AGENT);
    s.send(AGENT, 1, withdrawal("a"));
    s.send(AGENT, 2, prompt("a"));
    s.send(AGENT, 3, prompt("a"));
    let long = Ask {
        text: "x".repeat(2_001),
        ..Ask::new("b")
    };
    s.send(AGENT, 4, long.request());
    s.assert_over(&[
        done(1),
        ended(2, PromptEnd::Withdrawn),
        ended(3, PromptEnd::PaneVisible),
        ended(4, PromptEnd::PaneVisible),
    ]);
    s.person_leaves();
    s.send(SECOND_AGENT, 1, prompt("z"));
    for (request, id) in (5..).zip(["a", "b", "c", "d"]) {
        s.send(AGENT, request, prompt(id));
    }
    s.person_returns();
    s.assert_shows(&["z?"]);
    s.send(AGENT, 9, prompt("e"));
    assert_eq!(s.replies(AGENT), [ended(9, PromptEnd::PaneVisible)]);
}

#[test]
fn a_pane_that_came_into_view_before_the_y_ends_the_question() {
    let mut s = Scene::asked_out_of_view(REQUEST);
    assert_eq!(s.prompts(PERSON), [may_it_ask_a()]);
    s.person_returns();
    s.answer(PERSON, b"y");
    s.assert_over(&[ended(1, PromptEnd::PaneVisible)]);
}

#[test]
fn every_waiting_question_of_a_visible_pane_ends_in_its_turn() {
    let mut s = Scene::new(ALLOW);
    s.person_leaves();
    for (request, id) in (1..).zip(["a", "b", "c"]) {
        s.send(AGENT, request, prompt(id));
    }
    s.person_returns();
    assert_eq!(s.replies(AGENT), [ended(1, PromptEnd::PaneVisible)]);
    s.after(QUESTION_GAP);
    s.assert_over(&[
        ended(2, PromptEnd::PaneVisible),
        ended(3, PromptEnd::PaneVisible),
    ]);
}

#[test]
fn the_question_after_one_that_ended_so_shows_at_once() {
    let mut s = Scene::new(ALLOW);
    s.wire.hello(SECOND_AGENT, None);
    s.wire.queued(SECOND_AGENT);
    s.person_leaves();
    s.send(AGENT, 1, prompt("a"));
    s.send(AGENT, 2, prompt("b"));
    s.send(SECOND_AGENT, 1, prompt("c"));
    s.person_returns();
    assert_eq!(s.replies(AGENT), [ended(1, PromptEnd::PaneVisible)]);
    s.after(QUESTION_GAP.saturating_sub(MS_1));
    s.assert_shows(&[]);
    s.after(MS_1);
    assert_eq!(s.replies(AGENT), [ended(2, PromptEnd::PaneVisible)]);
    assert_eq!(s.questions(PERSON), ["c?"], "no second gap");
}

#[test]
fn a_waiting_question_is_judged_on_the_client_in_use() {
    let mut s = Scene::new(ALLOW);
    s.other_in_its_own_session();
    s.send(AGENT, 1, prompt("a"));
    s.send(AGENT, 2, prompt("b"));
    assert_eq!(s.replies(AGENT), []);
    s.input(PERSON, b"x");
    assert_eq!(s.replies(AGENT), [ended(2, PromptEnd::PaneVisible)]);
    assert_eq!(s.questions(OTHER), ["a?"], "the box that is up stays");
}
