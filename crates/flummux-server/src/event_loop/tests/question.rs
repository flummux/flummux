//! An agent's question, through the wire: asked in a box of the person's,
//! answered once however it ends, and taken down with whatever it was for.

mod gap;
mod outlive;
mod summary;
mod visible;
mod withdraw;

use flummux_protocol::{AgentReply, AgentRequest, PromptEnd, PromptOption};

use super::confirm::{
    AGENT, OTHER, PERSON, SECOND_AGENT, Scene, body as confirming, denied, done, kill,
};
use super::*;
use crate::command::{Actor, Command};
use crate::floating::tests::{Y, float};
use crate::floating::{ANSWER_GUARD, Body, QUESTION_GAP};
use crate::testing::{config_from, loaded_config};

/// The `[agents]` lines that allow questions.
const ALLOW: &str = "allow = [\"client.prompt\"]";
/// The `[agents]` lines that ask the person before each question.
const REQUEST: &str = "request = [\"client.prompt\"]";
/// How long a question with a time limit stays, in milliseconds.
const LASTS_MS: u64 = 5_000;
/// [`LASTS_MS`].
const LASTS: Duration = Duration::from_millis(LASTS_MS);
const MS_1: Duration = Duration::from_millis(1);

/// The parts of a [`AgentRequest::PromptUser`] a test changes.
#[derive(Clone)]
struct Ask {
    id: String,
    title: Option<String>,
    text: String,
    labels: Vec<String>,
    description: Option<String>,
    multiple: bool,
    allow_text: bool,
    timeout_ms: Option<u64>,
    wait_ms: Option<u64>,
}

impl Ask {
    /// The question `id`, which asks `{id}?` with the options `red`, `green`
    /// and `blue`.
    fn new(id: &str) -> Ask {
        Ask {
            id: id.to_owned(),
            title: None,
            text: format!("{id}?"),
            labels: ["red", "green", "blue"].map(str::to_owned).to_vec(),
            description: None,
            multiple: false,
            allow_text: false,
            timeout_ms: None,
            wait_ms: None,
        }
    }

    fn request(self) -> AgentRequest {
        let option = |label| PromptOption {
            label,
            description: self.description.clone(),
        };
        AgentRequest::PromptUser {
            id: self.id,
            title: self.title,
            text: self.text,
            options: self.labels.into_iter().map(option).collect(),
            multiple: self.multiple,
            allow_text: self.allow_text,
            timeout_ms: self.timeout_ms,
            wait_ms: self.wait_ms,
        }
    }
}

/// The request to ask [`Ask::new`] of `id`.
fn prompt(id: &str) -> AgentRequest {
    Ask::new(id).request()
}

/// The request to ask `id` for [`LASTS`].
fn timed(id: &str) -> AgentRequest {
    Ask {
        timeout_ms: Some(LASTS_MS),
        ..Ask::new(id)
    }
    .request()
}

/// Request `id` answered that its question ended as `end`.
fn ended(id: u64, end: PromptEnd) -> (u64, Result<AgentReply, String>) {
    (id, Ok(AgentReply::Prompted { end }))
}

/// Request `id` answered with the options `chosen` and `text`.
fn answered(id: u64, chosen: &[u8], text: Option<&str>) -> (u64, Result<AgentReply, String>) {
    let end = PromptEnd::Answered {
        chosen: chosen.to_vec(),
        text: text.map(str::to_owned),
    };
    ended(id, end)
}

impl Scene {
    /// The scene under [`ALLOW`] with agent 0's request 1, the question `a`,
    /// on the person's screen.
    fn questioned() -> Scene {
        let mut s = Scene::outside(ALLOW);
        s.send(AGENT, 1, prompt("a"));
        s.assert_shows(&["a?"]);
        s
    }

    /// The scene under the `[agents]` lines `agents` with agent 0, started in
    /// `%0`, having asked `a` with request 1 after the person left that pane.
    fn asked_out_of_view(agents: &str) -> Scene {
        let mut s = Scene::new(agents);
        s.person_leaves();
        s.send(AGENT, 1, prompt("a"));
        s
    }

    /// Has the person open window 1, which hides `%0`.
    fn person_leaves(&mut self) {
        self.input(PERSON, b"\x02c");
        self.wire.state.start_queued_panes();
    }

    /// Brings `%0` back to the person's screen from a command line, which
    /// works also while a box has their keys.
    fn person_returns(&mut self) {
        self.wire
            .command_line(OTHER, &["select-window", "-t", "w:0"]);
    }

    /// [`Scene::questioned`] with request 2, the question `b`, waiting.
    fn questioned_twice() -> Scene {
        let mut s = Scene::questioned();
        s.send(AGENT, 2, prompt("b"));
        s.assert_shows(&["a?"]);
        s
    }

    /// The scene under [`REQUEST`] with agent 0's questions `ids`, asked from
    /// request 1 on, of which the person has allowed the first four.
    fn four_allowed_of(ids: &[&str]) -> Scene {
        let mut s = Scene::outside(REQUEST);
        for (request, id) in (1..).zip(ids) {
            s.send(AGENT, request, prompt(id));
        }
        for _ in 1..=4 {
            s.answer(PERSON, b"y");
        }
        s.assert_shows(&["a?"]);
        s
    }

    /// Asks agent 0's questions `b` to `e`, after an `a` that is open, with
    /// requests 2 to 5, and asserts that the last alone is one too many.
    #[track_caller]
    fn ask_to_the_limit(&mut self) {
        for (request, id) in (2..).zip(["b", "c", "d", "e"]) {
            self.send(AGENT, request, prompt(id));
        }
        assert_eq!(self.replies(AGENT), [ended(5, PromptEnd::TooMany)]);
    }

    /// Has the person dismiss the question on their screen and asserts that
    /// it answers agent 0's request `id`, and that nothing else does.
    #[track_caller]
    fn dismiss(&mut self, id: u64) {
        self.press(PERSON, &[b"\x07"]);
        assert_eq!(self.replies(AGENT), [ended(id, PromptEnd::Dismissed)]);
    }

    /// The texts of the questions client `n` holds.
    fn questions(&self, n: u64) -> Vec<String> {
        let floats = self.wire.state.floats_on(ClientId(n)).into_iter();
        floats
            .filter_map(|float| match &float.body {
                Body::Question { question, .. } => Some(question.text.clone()),
                _ => None,
            })
            .collect()
    }

    /// The title of the question on the person's screen.
    fn title(&self) -> String {
        let floats = self.wire.state.floats_on(ClientId(PERSON));
        match &floats[..] {
            [float] => match &float.body {
                Body::Question { asker, .. } => asker.title(80),
                body => panic!("{body:?}"),
            },
            floats => panic!("{floats:?}"),
        }
    }

    /// Asserts that the person holds the questions `texts` and that no agent
    /// was told anything.
    #[track_caller]
    fn assert_shows(&mut self, texts: &[&str]) {
        assert_eq!(self.questions(PERSON), texts);
        assert_eq!(self.replies(AGENT), []);
    }

    /// Asserts that agent 0 was told `replies` alone and nobody is asked
    /// anything.
    #[track_caller]
    fn assert_over(&mut self, replies: &[(u64, Result<AgentReply, String>)]) {
        assert_eq!(self.replies(AGENT), replies);
        for n in [PERSON, OTHER] {
            assert!(self.wire.state.floats_on(ClientId(n)).is_empty(), "{n}");
        }
        assert!(self.wire.state.pending.is_empty(), "nothing waits");
        assert_eq!(self.wire.state.questions.open_count(), 0, "none is open");
    }

    /// Lets the pause of the question on client `n`'s screen pass, then
    /// types each of `keys` alone, drawing after each.
    fn press(&mut self, n: u64, keys: &[&[u8]]) {
        self.wire.clock.advance(ANSWER_GUARD);
        for key in keys {
            self.wire.state.render_dirty();
            self.input(n, key);
        }
    }

    /// Has client `n` choose the first option of its question, and asserts
    /// that it answers agent 0's request `id` and ends the last one.
    #[track_caller]
    fn chooses_first(&mut self, n: u64, id: u64) {
        self.press(n, &[b"1", b"\r"]);
        self.assert_over(&[answered(id, &[0], None)]);
    }

    /// Reloads the configuration with the `[agents]` lines `agents`.
    fn reload(&mut self, agents: &str) {
        let config = config_from(&format!("[agents]\n{agents}\n"));
        self.wire.state.handle(StateMsg::ConfigLoaded {
            seq: 0,
            result: Box::new(Ok(loaded_config(config))),
        });
    }

    /// Closes client `n`'s connection.
    fn disconnect(&mut self, n: u64) {
        let client = ClientId(n);
        self.wire.state.handle(StateMsg::ClientGone { client });
    }

    /// Detaches the person's client.
    fn detach_person(&mut self) {
        self.detach(PERSON);
    }

    /// Detaches client `n`.
    fn detach(&mut self, n: u64) {
        let client = ClientId(n);
        let detach = Command::DetachClient { client, from: None };
        let detached = self.wire.state.dispatch(&Actor::Human { client }, detach);
        detached.expect("it is attached");
        self.after(Duration::ZERO);
    }
}

#[test]
fn a_question_is_denied_by_default() {
    let mut s = Scene::new("");
    s.send(AGENT, 1, prompt("a"));
    let replies = s.replies(AGENT);
    let [(1, Err(why))] = &replies[..] else {
        panic!("{replies:?}");
    };
    assert!(why.starts_with("client.prompt denied: "), "{why}");
    s.assert_over(&[]);
}

#[test]
fn an_answer_is_the_reply() {
    let mut s = Scene::questioned();
    s.press(PERSON, &[b"2", b"\r"]);
    s.assert_over(&[answered(1, &[1], None)]);
    assert_eq!(s.typed(), b"");
}

#[test]
fn several_options_and_text_are_one_answer() {
    let mut s = Scene::outside(ALLOW);
    let asks = Ask {
        multiple: true,
        allow_text: true,
        ..Ask::new("a")
    };
    s.send(AGENT, 1, asks.request());
    s.press(PERSON, &[b"3", b"1", b"\x1b[A", b"x", b"\r"]);
    s.wire.state.render_dirty();
    s.press(PERSON, &[b"\r"]);
    s.assert_over(&[answered(1, &[0, 2], Some("x"))]);
}

#[test]
fn a_question_without_options_takes_text() {
    let mut s = Scene::outside(ALLOW);
    let asks = Ask {
        labels: Vec::new(),
        ..Ask::new("a")
    };
    s.send(AGENT, 1, asks.request());
    s.press(PERSON, &[b"yes", b"\r"]);
    s.assert_over(&[answered(1, &[], Some("yes"))]);
}

#[test]
fn an_emoji_typed_or_pasted_reaches_the_agent_as_its_box_shows_it() {
    for (emoji, sent) in [
        ("🇫🇷", "🇫🇷"),
        ("👍🏽", "👍🏽"),
        ("❤\u{fe0f}", "❤\u{fe0f}"),
        ("👨\u{200d}👩\u{200d}👧", "👨👩👧"),
    ] {
        for multiple in [false, true] {
            let mut s = Scene::outside(ALLOW);
            let asks = Ask {
                multiple,
                allow_text: true,
                ..Ask::new("a")
            };
            s.send(AGENT, 1, asks.request());
            let paste = format!("\x1b[200~{emoji}\x1b[201~");
            s.press(PERSON, &[b"\x1b[A", emoji.as_bytes(), paste.as_bytes()]);
            s.press(PERSON, &[b"\r"]);
            if multiple {
                s.wire.state.render_dirty();
                s.press(PERSON, &[b"\r"]);
            }
            s.assert_over(&[answered(1, &[], Some(&sent.repeat(2)))]);
        }
    }
}

#[test]
fn a_dismissal_is_the_reply() {
    let mut s = Scene::questioned();
    s.dismiss(1);
    s.assert_over(&[]);
}

#[test]
fn the_time_counts_from_when_a_question_first_shows_and_goes_on_while_covered() {
    let mut s = Scene::questioned();
    s.send(AGENT, 2, timed("b"));
    s.after(LASTS);
    s.dismiss(1);
    s.after(QUESTION_GAP);
    s.assert_shows(&["b?"]);
    let cover = float("ok?", &[Y], None);
    s.wire.state.open_float(ClientId(PERSON), cover);
    s.after(LASTS.saturating_sub(MS_1));
    s.assert_shows(&["b?"]);
    s.after(MS_1);
    assert_eq!(s.replies(AGENT), [ended(2, PromptEnd::Timeout)]);
    assert_eq!(s.questions(PERSON), [] as [&str; 0]);
}

#[test]
fn a_question_goes_with_its_client() {
    let gone = [ended(1, PromptEnd::ClientGone)];
    let mut detached = Scene::questioned();
    detached.detach_person();
    detached.assert_over(&gone);
    let mut closed = Scene::questioned();
    closed.disconnect(PERSON);
    closed.assert_over(&gone);
}

#[test]
fn a_killed_session_ends_its_question_and_the_waiting_one_goes_on_or_ends() {
    for other_is_left in [true, false] {
        let mut s = Scene::outside(ALLOW);
        s.other_in_its_own_session();
        if !other_is_left {
            s.detach(OTHER);
        }
        s.input(PERSON, b"x");
        s.send(AGENT, 1, prompt("a"));
        s.send(AGENT, 2, prompt("b"));
        s.wire.queued(OTHER);
        s.wire.command_line(OTHER, &["kill-session", "-t", "w"]);
        let mut replies = vec![ended(1, PromptEnd::ClientGone)];
        if !other_is_left {
            replies.push(ended(2, PromptEnd::NoClient));
        }
        assert_eq!(s.replies(AGENT), replies);
        assert_eq!(s.questions(OTHER).len(), usize::from(other_is_left));
        if other_is_left {
            s.chooses_first(OTHER, 2);
        }
        s.assert_over(&[]);
    }
}

#[test]
fn with_nobody_attached_a_question_ends_at_once_waiting_or_not() {
    let mut s = Scene::questioned_twice();
    s.detach_person();
    s.assert_over(&[
        ended(1, PromptEnd::ClientGone),
        ended(2, PromptEnd::NoClient),
    ]);
    s.send(AGENT, 3, prompt("c"));
    s.assert_over(&[ended(3, PromptEnd::NoClient)]);
}

#[test]
fn the_next_question_goes_to_the_client_in_use() {
    let mut s = Scene::outside(ALLOW);
    s.other_in_its_own_session();
    s.input(PERSON, b"x");
    s.send(AGENT, 1, prompt("a"));
    s.send(AGENT, 2, prompt("b"));
    s.assert_shows(&["a?"]);
    s.detach_person();
    assert_eq!(s.replies(AGENT), [ended(1, PromptEnd::ClientGone)]);
    assert_eq!(s.questions(OTHER), ["b?"]);
    s.chooses_first(OTHER, 2);
}

#[test]
fn a_client_that_comes_into_use_is_asked_the_next_question() {
    let mut s = Scene::questioned_twice();
    s.send(AGENT, 3, prompt("c"));
    s.assert_shows(&["a?"]);
    s.other_in_its_own_session();
    assert_eq!(s.questions(OTHER), ["b?"]);
    s.assert_shows(&["a?"]);
    s.press(OTHER, &[b"\x07"]);
    s.after(QUESTION_GAP);
    assert_eq!(s.questions(OTHER), ["c?"]);
    assert_eq!(s.replies(AGENT), [ended(2, PromptEnd::Dismissed)]);
}

#[test]
fn a_question_that_does_not_fit_ends_and_the_next_is_asked() {
    let mut s = Scene::questioned();
    let tiny = Size::new(12, 3);
    s.wire.request(PERSON, ClientMessage::Resize(tiny));
    s.assert_over(&[ended(1, PromptEnd::CannotShow)]);
    s.after(QUESTION_GAP);
    s.send(AGENT, 2, prompt("b"));
    s.send(AGENT, 3, prompt("c"));
    s.assert_over(&[
        ended(2, PromptEnd::CannotShow),
        ended(3, PromptEnd::CannotShow),
    ]);
}

#[test]
fn text_over_a_limit_cannot_show_nor_is_the_person_asked_about_it() {
    let long = |n: usize| "x".repeat(n);
    let too_long = [
        Ask {
            title: Some(long(65)),
            ..Ask::new("a")
        },
        Ask {
            text: long(2_001),
            ..Ask::new("a")
        },
        Ask {
            labels: vec![long(101)],
            ..Ask::new("a")
        },
        Ask {
            description: Some(long(501)),
            ..Ask::new("a")
        },
    ];
    for agents in [ALLOW, REQUEST] {
        let mut s = Scene::outside(agents);
        for asks in too_long.clone() {
            s.send(AGENT, 1, asks.request());
            s.assert_over(&[ended(1, PromptEnd::CannotShow)]);
        }
    }
}

#[test]
fn a_fifth_unfinished_question_is_too_many() {
    let mut s = Scene::questioned();
    s.second_agent();
    s.ask_to_the_limit();
    s.send(SECOND_AGENT, 1, prompt("a"));
    assert_eq!(s.replies(SECOND_AGENT), [], "it has its own four");
    s.dismiss(1);
    s.send(AGENT, 6, prompt("e"));
    assert_eq!(s.replies(AGENT), [], "one ended, so there is room");
}

/// Asks of each kind the server refuses, with what the agent is told.
fn invalid_asks() -> Vec<(Ask, &'static str)> {
    const ID: &str = "id must be 1 to 64 bytes with no hidden characters";
    const TIMEOUT: &str = "timeout must be 1000 to 86400000 ms, not ";
    let base = || Ask::new("a");
    let with_id = |id: &str| Ask {
        id: id.to_owned(),
        ..base()
    };
    let for_ms = |ms| Ask {
        timeout_ms: Some(ms),
        ..base()
    };
    vec![
        (with_id(""), ID),
        (with_id(&"x".repeat(65)), ID),
        (with_id("a\u{200b}"), ID),
        (with_id("a\n"), ID),
        (
            Ask {
                text: " \n".to_owned(),
                ..base()
            },
            "text must not be empty",
        ),
        (
            Ask {
                labels: vec!["a".to_owned(), " ".to_owned()],
                ..base()
            },
            "an option's label must not be empty",
        ),
        (
            Ask {
                labels: vec!["a".to_owned(); 10],
                ..base()
            },
            "a question has at most 9 options, not 10",
        ),
        (
            Ask {
                labels: Vec::new(),
                multiple: true,
                ..base()
            },
            "multiple needs options",
        ),
        (for_ms(999), TIMEOUT),
        (for_ms(86_400_001), TIMEOUT),
    ]
}

#[test]
fn an_invalid_question_is_an_error_whoever_asks() {
    for agents in [ALLOW, REQUEST, ""] {
        let mut s = Scene::outside(agents);
        for (asks, expected) in invalid_asks() {
            s.send(AGENT, 1, asks.request());
            let replies = s.replies(AGENT);
            let [(1, Err(why))] = &replies[..] else {
                panic!("{replies:?}");
            };
            assert!(why.starts_with(expected), "{why}");
            s.assert_over(&[]);
        }
    }
}

#[test]
fn the_limits_themselves_are_allowed() {
    let mut s = Scene::outside(ALLOW);
    for timeout_ms in [1_000, 86_400_000] {
        let asks = Ask {
            id: "é".repeat(32),
            title: Some("t".repeat(64)),
            text: "x".repeat(2_000),
            labels: vec!["l".repeat(100); 9],
            description: Some("d".repeat(500)),
            timeout_ms: Some(timeout_ms),
            ..Ask::new("a")
        };
        s.send(AGENT, 1, asks.request());
        assert_eq!(s.questions(PERSON).len(), 1);
        s.after(Duration::from_millis(timeout_ms));
        s.assert_over(&[ended(1, PromptEnd::Timeout)]);
        s.after(QUESTION_GAP);
    }
}

#[test]
fn an_id_in_use_is_an_error_on_its_own_connection_alone() {
    let mut s = Scene::questioned();
    s.second_agent();
    s.send(AGENT, 2, prompt("a"));
    let in_use = "id \"a\" is still in use by another of your questions";
    assert_eq!(s.replies(AGENT), [denied(2, in_use)]);
    s.send(SECOND_AGENT, 1, prompt("a"));
    assert_eq!(s.replies(SECOND_AGENT), []);
    s.press(PERSON, &[b"\x07"]);
    s.replies(AGENT);
    s.send(AGENT, 3, prompt("a"));
    assert_eq!(s.replies(AGENT), [], "it is free again");
}

#[test]
fn a_denied_agent_learns_nothing_but_the_denial() {
    let mut s = Scene::new("");
    s.detach_person();
    let long = Ask {
        text: "x".repeat(2_001),
        ..Ask::new("a")
    };
    s.send(AGENT, 1, withdraw::withdrawal("a"));
    assert_eq!(s.replies(AGENT), [done(1)]);
    s.send(AGENT, 2, long.request());
    let denial = "client.prompt denied: agents may not ask a person questions unless allowed in \
                  [agents] allow";
    s.assert_over(&[denied(2, denial)]);
}

#[test]
fn the_title_says_where_the_agent_is_when_its_question_shows() {
    let mut s = Scene::asked_out_of_view(ALLOW);
    assert_eq!(s.title(), "agent 0 test agent in w:0.0 asks");
    s.send(AGENT, 2, prompt("b"));
    let rename = ["rename-session", "-t", "w", "work"];
    s.wire.command_line(OTHER, &rename);
    s.press(PERSON, &[b"\x07"]);
    s.after(QUESTION_GAP);
    assert_eq!(s.title(), "agent 0 test agent in work:0.0 asks");
}

#[test]
fn the_title_names_no_place_once_the_agents_pane_has_gone() {
    let mut s = Scene::new("allow = [\"client.prompt\", \"pane.kill\"]");
    s.input(PERSON, b"\x02c");
    s.wire.state.start_queued_panes();
    s.send(AGENT, 1, kill(0));
    assert_eq!(s.replies(AGENT), [done(1)]);
    s.send(AGENT, 2, prompt("a"));
    assert_eq!(s.title(), "agent 0 test agent asks");
}

#[test]
fn a_question_marks_hidden_characters() {
    let mut s = Scene::outside(ALLOW);
    let asks = Ask {
        text: "a\u{202e}\x1b[31mb".to_owned(),
        ..Ask::new("a")
    };
    s.send(AGENT, 1, asks.request());
    assert_eq!(s.questions(PERSON), ["a\u{fffd}\u{fffd}[31mb"]);
}

/// The body of the prompt that asks whether agent 0 may ask `a`.
fn may_it_ask_a() -> String {
    let action = "prompt-user \"a?\", to choose from \"red\", \"green\", \"blue\"";
    confirming(action, 0)
}

#[test]
fn a_question_in_request_is_asked_about_first() {
    let mut s = Scene::outside(REQUEST);
    s.send(AGENT, 1, timed("a"));
    assert_eq!(s.prompts(PERSON), [may_it_ask_a()]);
    assert_eq!(s.questions(PERSON), [] as [&str; 0]);
    s.send(AGENT, 2, prompt("a"));
    assert_eq!(s.replies(AGENT).len(), 1, "the id is in use meanwhile");
    s.answer(PERSON, b"y");
    assert_eq!(s.prompts(PERSON), [] as [&str; 0]);
    s.assert_shows(&["a?"]);
    s.after(LASTS);
    s.assert_over(&[ended(1, PromptEnd::Timeout)]);
}

#[test]
fn the_person_is_not_asked_about_a_fifth_unfinished_question() {
    let mut s = Scene::four_allowed_of(&["a", "b", "c", "d"]);
    s.send(AGENT, 5, prompt("e"));
    assert_eq!(s.replies(AGENT), [ended(5, PromptEnd::TooMany)]);
    assert_eq!(s.prompts(PERSON), [] as [&str; 0]);
}

#[test]
fn questions_still_being_confirmed_count_once_they_are_allowed() {
    let mut s = Scene::four_allowed_of(&["a", "b", "c", "d", "e"]);
    s.answer(PERSON, b"y");
    assert_eq!(s.replies(AGENT), [ended(5, PromptEnd::TooMany)]);
}

#[test]
fn a_question_the_person_refuses_is_denied() {
    let mut s = Scene::outside(REQUEST);
    s.send(AGENT, 1, prompt("a"));
    s.answer(PERSON, b"n");
    s.assert_over(&[denied(1, "client.prompt denied: the user refused it")]);
}

#[test]
fn a_question_too_long_to_confirm_whole_is_denied() {
    let mut s = Scene::outside(REQUEST);
    let asks = Ask {
        text: "x".repeat(1_500),
        ..Ask::new("a")
    };
    s.send(AGENT, 1, asks.request());
    let denial = "client.prompt denied: too long to show the user in a prompt";
    s.assert_over(&[denied(1, denial)]);
}

#[test]
fn a_waiting_question_blocks_no_other_request() {
    let mut s = Scene::questioned_twice();
    s.send(AGENT, 3, AgentRequest::ListSessions);
    let replies = s.replies(AGENT);
    assert!(
        matches!(&replies[..], [(3, Ok(AgentReply::Sessions { .. }))]),
        "{replies:?}"
    );
    s.assert_shows(&["a?"]);
}

#[test]
fn a_closed_connection_takes_its_questions_down() {
    let mut s = Scene::questioned();
    s.second_agent();
    s.send(AGENT, 2, prompt("b"));
    s.send(SECOND_AGENT, 1, prompt("c"));
    s.disconnect(AGENT);
    s.after(QUESTION_GAP);
    s.assert_shows(&["c?"]);
    s.press(PERSON, &[b"\x07"]);
    assert_eq!(
        s.replies(SECOND_AGENT),
        [ended(1, PromptEnd::Dismissed)],
        "the other agent's is as it was"
    );
    s.assert_over(&[]);
}

#[test]
fn a_cancelled_call_takes_its_question_down() {
    let mut s = Scene::questioned_twice();
    s.send(AGENT, 3, AgentRequest::Cancel { id: 2 });
    let cancelled = |id| denied(id, "request cancelled");
    assert_eq!(s.replies(AGENT), [cancelled(2), done(3)]);
    s.assert_shows(&["a?"]);
    s.send(AGENT, 4, AgentRequest::Cancel { id: 1 });
    s.assert_over(&[cancelled(1), done(4)]);
    s.after(QUESTION_GAP);
    s.send(AGENT, 5, prompt("a"));
    s.assert_shows(&["a?"]);
}

#[test]
fn a_reload_that_denies_ends_the_question() {
    for (agents, why) in [
        ("", "agents may not ask a person questions unless allowed"),
        (
            REQUEST,
            "the policy changed and now needs the user's confirmation",
        ),
    ] {
        let mut s = Scene::questioned();
        s.send(AGENT, 2, prompt("b"));
        s.reload(ALLOW);
        s.assert_shows(&["a?"]);
        s.reload(agents);
        let replies = s.replies(AGENT);
        assert_eq!(replies.len(), 2, "{replies:?}");
        for (at, (id, result)) in (1..).zip(&replies) {
            let told = result.as_ref().unwrap_err();
            assert_eq!(*id, at);
            let expected = format!("client.prompt denied: {why}");
            assert!(told.starts_with(&expected), "{told}");
        }
        s.assert_over(&[]);
    }
}

#[test]
fn a_key_held_at_a_reload_that_ends_the_question_goes_nowhere() {
    let mut s = Scene::questioned();
    s.input(PERSON, b"\x1b[1;");
    s.reload("");
    assert_eq!(s.questions(PERSON), [] as [&str; 0]);
    s.input(PERSON, b"rm\r");
    assert_eq!(s.typed(), b"");
}

#[test]
fn a_stopping_server_answers_every_question() {
    let mut s = Scene::questioned_twice();
    s.wire.state.handle(StateMsg::Shutdown);
    let exited = |id| denied(id, "server exited");
    assert_eq!(s.replies(AGENT), [exited(1), exited(2)]);
}
