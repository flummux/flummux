//! Telling the person outside flummux that an agent waits or has finished.

use flummux_protocol::NotificationSequence;
use flummux_protocol::ReportedState::{Idle, Waiting, Working};

use super::super::wire::Wire;
use super::*;
use crate::job::JobStart;
use crate::state::Effect;

/// The titles.
const WAITS: &str = "An agent waits for you";
const FINISHED: &str = "An agent has finished";
/// How a text begins that is about agent 0, started in `%0`.
const AGENT_0: &str = "agent 0 test agent in w:0";

/// The `[agents]` lines `agents`, notifications by OSC 777 and the bell, and
/// the `[options.notifications]` lines `more`.
fn config(agents: &str, more: &str) -> String {
    format!("[agents]\n{agents}\n[options.notifications]\nterminal = \"osc777\"\n{more}\n")
}

impl Scene {
    /// The scene under [`config`] with questions allowed.
    fn notifying(more: &str) -> Scene {
        Scene::configured(&config(ALLOW, more))
    }

    /// The notifications and bells client `n` was sent since the last look.
    fn told(&mut self, n: u64) -> Vec<ServerMessage> {
        let mut told = self.wire.queued(n);
        told.retain(|msg| {
            matches!(
                msg,
                ServerMessage::Notification { .. } | ServerMessage::Bell
            )
        });
        told
    }

    /// Asserts that client `n` was sent one bell and one notification, of
    /// `title` and `text`.
    #[track_caller]
    fn assert_told(&mut self, n: u64, title: &str, text: &str) {
        let told = self.told(n);
        let notification = ServerMessage::Notification {
            sequence: NotificationSequence::Osc777,
            title: title.to_owned(),
            text: text.to_owned(),
        };
        assert!(told.contains(&notification), "{told:?}");
        assert!(told.contains(&ServerMessage::Bell), "{told:?}");
        assert_eq!(told.len(), 2, "{told:?}");
    }

    /// The notification commands queued since the last look.
    fn commands(&mut self) -> Vec<JobStart> {
        let effects = self.wire.state.take_effects().into_iter();
        effects
            .filter_map(|effect| match effect {
                Effect::Notify(start) => Some(start),
                _ => None,
            })
            .collect()
    }

    /// Has the person leave `%0` and agent 0 ask `a` with request 1, of which
    /// they are told.
    #[track_caller]
    fn asks_and_is_told(&mut self) {
        self.person_leaves();
        self.send(AGENT, 1, prompt("a"));
        self.assert_told(PERSON, WAITS, &format!("{AGENT_0} asks: a?"));
    }

    /// Has agent 0, whose request 1 is a question still open, ask `b` with
    /// request 2 and the person dismiss both, and asserts that they are told
    /// nothing.
    #[track_caller]
    fn asks_again_and_both_are_dismissed(&mut self) {
        self.send(AGENT, 2, prompt("b"));
        self.dismiss(1);
        self.after(QUESTION_GAP);
        self.dismiss(2);
        assert_eq!(self.told(PERSON), []);
    }

    /// The scene with agent 0, idle, having asked `a` and the person told.
    fn asked_and_told() -> Scene {
        let mut s = Scene::notifying("");
        s.reports(AGENT, Idle);
        s.asks_and_is_told();
        s
    }

    /// Has the terminal of client `n`, once asked, say whether it has focus.
    fn says_focus(&mut self, n: u64, focused: bool) {
        self.wire.state.render_dirty();
        self.input(n, if focused { b"\x1b[I" } else { b"\x1b[O" });
    }

    /// Draws, then gives whether the person's terminal was last asked to
    /// report its focus, if it was told anything since the last look.
    fn asked_for_focus(&mut self) -> Option<bool> {
        self.wire.state.render_dirty();
        let told = self.wire.queued(PERSON).into_iter().rev();
        told.into_iter().find_map(|msg| match msg {
            ServerMessage::HostModes { focus_events, .. } => Some(focus_events),
            _ => None,
        })
    }

    /// Reloads the configuration with the `[options.notifications]` lines
    /// `options`.
    fn reload_notifications(&mut self, options: &str) {
        self.reload(&format!("[options.notifications]\n{options}"));
    }
}

#[test]
fn a_terminal_is_asked_for_its_focus_while_that_decides() {
    let mut s = Scene::new("");
    assert_eq!(s.asked_for_focus(), Some(true));
    s.says_focus(PERSON, true);
    for (options, asked) in [
        ("when = \"always\"", false),
        ("bell = false\ncommand = [\"x\"]", true),
        ("bell = false\nterminal = \"osc9\"", true),
        ("bell = false", false),
        ("", true),
    ] {
        s.reload_notifications(options);
        assert_eq!(s.asked_for_focus(), Some(asked), "{options}");
    }
    s.reports(AGENT, Waiting);
    assert_eq!(s.told(PERSON), [ServerMessage::Bell], "focus was forgotten");
}

#[test]
fn a_focus_report_that_comes_once_none_is_asked_for_holds_nothing_back() {
    let mut s = Scene::new("");
    assert_eq!(s.asked_for_focus(), Some(true));
    s.reload_notifications("when = \"always\"");
    s.says_focus(PERSON, true);
    s.reload_notifications("");
    s.told(PERSON);
    s.reports(AGENT, Waiting);
    assert_eq!(s.told(PERSON), [ServerMessage::Bell]);
}

#[test]
fn a_terminal_is_not_asked_for_its_focus_before_an_agent_connects() {
    let mut wire = Wire::in_session();
    wire.state.render_dirty();
    let asked = |msg: &ServerMessage| {
        matches!(
            msg,
            ServerMessage::HostModes {
                focus_events: true,
                ..
            }
        )
    };
    assert!(!wire.queued(PERSON).iter().any(asked));
}

#[test]
fn focus_asked_for_notifications_is_not_passed_to_panes() {
    let mut s = Scene::new("");
    assert_eq!(s.asked_for_focus(), Some(true));
    s.wire.state.pane_output(PANE, b"\x1b[?1004h");
    s.input(PERSON, b"\x1b[O");
    s.input(PERSON, b"\x1b[I");
    assert_eq!(s.typed(), b"");
}

#[test]
fn an_agent_that_reports_waiting_is_told_once() {
    let mut s = Scene::notifying("");
    s.reports(AGENT, Waiting);
    s.assert_told(PERSON, WAITS, AGENT_0);
    s.reports(AGENT, Waiting);
    assert_eq!(s.told(PERSON), []);
}

#[test]
fn an_agent_that_finishes_is_told_with_its_pane_on_show_or_not() {
    let mut s = Scene::notifying("");
    s.reports(AGENT, Idle);
    s.reports(AGENT, Working);
    assert_eq!(s.told(PERSON), []);
    s.reports(AGENT, Idle);
    s.assert_told(PERSON, FINISHED, AGENT_0);
    s.reports(AGENT, Working);
    s.person_leaves();
    s.reports(AGENT, Idle);
    s.assert_told(PERSON, FINISHED, AGENT_0);
    s.reports(AGENT, Idle);
    s.person_returns();
    assert_eq!(s.told(PERSON), []);
}

#[test]
fn an_agent_that_disconnects_has_not_finished() {
    let mut s = Scene::notifying("");
    s.second_agent();
    s.reports(AGENT, Working);
    s.disconnect(AGENT);
    s.disconnect(SECOND_AGENT);
    assert_eq!(s.told(PERSON), []);
}

#[test]
fn a_question_is_told_with_its_text() {
    let mut s = Scene::asked_and_told();
    s.asks_again_and_both_are_dismissed();
}

#[test]
fn an_agent_that_goes_idle_with_a_question_open_finishes_with_the_question() {
    let mut s = Scene::notifying("");
    s.reports(AGENT, Working);
    s.asks_and_is_told();
    s.reports(AGENT, Idle);
    assert_eq!(s.told(PERSON), []);
    s.press(PERSON, &[b"\x07"]);
    s.assert_told(PERSON, FINISHED, AGENT_0);
}

#[test]
fn a_confirmation_is_told_by_its_kinds_alone() {
    let mut s = Scene::configured(&config("request = [\"pane.kill\"]", ""));
    s.send(AGENT, 1, kill(0));
    s.assert_told(PERSON, WAITS, &format!("{AGENT_0} asks to run pane.kill"));
}

#[test]
fn a_question_the_person_first_allows_is_told_once() {
    let mut s = Scene::started(&config(REQUEST, ""), None);
    s.send(AGENT, 1, prompt("a"));
    let text = "agent 0 test agent asks to run client.prompt";
    s.assert_told(PERSON, WAITS, text);
    s.answer(PERSON, b"y");
    assert_eq!(s.questions(PERSON), ["a?"]);
    assert_eq!(s.told(PERSON), []);
}

#[test]
fn an_agent_outside_any_pane_is_told_when_it_begins_to_ask() {
    let mut s = Scene::started(&config(ALLOW, ""), None);
    s.send(AGENT, 1, prompt("a"));
    s.assert_told(PERSON, WAITS, "agent 0 test agent asks: a?");
    s.asks_again_and_both_are_dismissed();
    s.send(AGENT, 3, prompt("c"));
    s.assert_told(PERSON, WAITS, "agent 0 test agent asks: c?");
}

#[test]
fn an_agent_whose_pane_closes_while_it_asks_is_not_told_again() {
    let mut s = Scene::asked_and_told();
    s.wire.command_line(OTHER, &["kill-pane", "-t", "%0"]);
    s.after(Duration::ZERO);
    assert_eq!(s.told(PERSON), []);
}

#[test]
fn of_two_agents_in_a_pane_the_one_that_asks_is_named() {
    let mut s = Scene::notifying("");
    s.second_agent();
    s.person_leaves();
    s.send(SECOND_AGENT, 1, prompt("a"));
    s.assert_told(PERSON, WAITS, "agent 1 test agent in w:0 asks: a?");
}

#[test]
fn an_agents_text_is_one_bounded_line_without_hidden_characters() {
    let mut s = Scene::notifying("");
    s.person_leaves();
    let asks = Ask {
        text: format!("a\nb\u{202e}{}", "é".repeat(300)),
        ..Ask::new("a")
    };
    s.send(AGENT, 1, asks.request());
    let start = format!("{AGENT_0} asks: a b\u{FFFD}");
    let kept = "é".repeat(255 - start.chars().count());
    s.assert_told(PERSON, WAITS, &format!("{start}{kept}…"));
}

#[test]
fn by_default_the_bell_rings_and_nothing_else_happens() {
    let mut s = Scene::new("");
    s.reports(AGENT, Waiting);
    assert_eq!(s.told(PERSON), [ServerMessage::Bell]);
    assert_eq!(s.commands(), []);
}

#[test]
fn the_options_of_window_bells_do_not_decide_whether_it_rings() {
    let mut s = Scene::configured("[options]\nbell-action = \"none\"\nvisual-bell = \"on\"");
    s.reports(AGENT, Waiting);
    assert_eq!(s.told(PERSON), [ServerMessage::Bell]);
}

#[test]
fn the_bell_can_be_turned_off() {
    let mut s = Scene::notifying("bell = false");
    s.reports(AGENT, Waiting);
    let told = s.told(PERSON);
    assert!(
        matches!(told[..], [ServerMessage::Notification { .. }]),
        "{told:?}"
    );
}

#[test]
fn every_client_is_told_and_the_command_runs_once() {
    let mut s = Scene::notifying("command = [\"notify\", \"a\"]");
    s.other_in_its_own_session();
    s.reports(AGENT, Waiting);
    s.assert_told(PERSON, WAITS, AGENT_0);
    s.assert_told(OTHER, WAITS, AGENT_0);
    let commands = s.commands();
    let [start] = &commands[..] else {
        panic!("{commands:?}");
    };
    assert_eq!(start.command, "notify");
    let args = ["a", WAITS, AGENT_0].map(str::to_owned);
    assert_eq!(start.args.as_deref(), Some(&args[..]));
}

#[test]
fn the_command_runs_with_nobody_attached() {
    let mut s = Scene::notifying("command = [\"notify\"]");
    s.reports(AGENT, Working);
    s.detach_person();
    s.reports(AGENT, Idle);
    assert_eq!(s.commands().len(), 1);
    assert_eq!(s.told(PERSON), []);
}

#[test]
fn one_focused_terminal_holds_a_notification_back() {
    let mut s = Scene::notifying("command = [\"notify\"]");
    s.other_in_its_own_session();
    s.says_focus(PERSON, false);
    s.says_focus(OTHER, true);
    s.reports(AGENT, Waiting);
    s.says_focus(OTHER, false);
    assert_eq!((s.told(PERSON), s.told(OTHER)), (vec![], vec![]));
    assert_eq!(s.commands(), []);
    s.reports(AGENT, Working);
    s.reports(AGENT, Waiting);
    s.assert_told(PERSON, WAITS, AGENT_0);
    s.assert_told(OTHER, WAITS, AGENT_0);
    assert_eq!(s.commands().len(), 1);
}

#[test]
fn always_tells_a_focused_terminal_too() {
    let mut s = Scene::configured(
        "[options]\nfocus-events = true\n[options.notifications]\nwhen = \"always\"",
    );
    s.says_focus(PERSON, true);
    s.reports(AGENT, Waiting);
    assert_eq!(s.told(PERSON), [ServerMessage::Bell]);
}

#[test]
fn a_client_that_attaches_again_is_not_known_to_have_focus() {
    let mut s = Scene::notifying("");
    s.says_focus(PERSON, true);
    s.detach_person();
    s.wire.request(PERSON, attach_session("w", SIZE));
    s.reports(AGENT, Waiting);
    s.assert_told(PERSON, WAITS, AGENT_0);
}

#[test]
fn an_agent_cannot_set_how_the_person_is_notified() {
    let mut s = Scene::new("allow = [\"session.option\"]");
    let names = ["bell", "notifications.bell", "notifications.command"];
    for (id, name) in (1..).zip(names) {
        let set = AgentRequest::SetOption {
            session: None,
            name: name.to_owned(),
            value: Some("false".to_owned()),
        };
        s.send(AGENT, id, set);
        let replies = s.replies(AGENT);
        assert!(matches!(replies[..], [(_, Err(_))]), "{name}: {replies:?}");
    }
}
