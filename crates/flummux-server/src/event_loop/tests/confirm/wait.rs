//! The confirmation prompt with an agent's wait for a pane's output: a wait
//! the policy asks about starts only after the person's yes, never holds
//! its connection's reader while it is asked, and a reload that would ask
//! about a running wait ends it instead.

use flummux_protocol::WaitEnd;

use super::*;
use crate::outbox;

/// The agent's own pane, split from `%0`.
const P1: u32 = 1;
/// How long each wait below may run, in milliseconds.
const WAIT_MS: u32 = 60_000;
/// What a running wait is told when a reload would ask about it.
const NOW_ASKS: &str = "pane.read denied: the policy changed and now needs the user's \
                        confirmation, so call again to ask them";

/// A wait on `%pane` until it prints `ok`, or [`WAIT_MS`].
fn wait_ok(pane: u32) -> AgentRequest {
    AgentRequest::WaitPane {
        pane: Some(pane),
        pattern: Some("ok".to_owned()),
        quiet_ms: None,
        until_exit: false,
        timeout_ms: WAIT_MS,
        after: None,
    }
}

/// Request `id` answered as a wait that ended on `ended`, with `text`.
fn waited(id: u64, ended: WaitEnd, text: &str) -> (u64, Result<AgentReply, String>) {
    let text = text.to_owned();
    (
        id,
        Ok(AgentReply::Waited {
            ended,
            text,
            cut: false,
        }),
    )
}

impl Scene {
    /// The scene under [`REQUEST_READ`] with agent 0's request 1, a wait on
    /// `%0`, asked of the person and not yet answered.
    fn asking_to_wait_on_p0() -> Scene {
        let mut s = Scene::new(REQUEST_READ);
        s.send(AGENT, 1, wait_ok(0));
        assert_eq!(
            s.prompts(PERSON),
            [body(
                "wait-for-output %0 (zsh): for \"ok\", at most 60 s",
                0
            )]
        );
        assert_eq!(s.replies(AGENT), []);
        s
    }

    /// Has `%id` print `bytes` and lets the waits' matchers search it.
    fn print(&mut self, id: u32, bytes: &[u8]) {
        self.wire.state.pane_output(PaneId(id), bytes);
        self.wire.search();
    }
}

#[test]
fn a_wait_under_request_is_asked_and_y_starts_it() {
    let mut s = Scene::asking_to_wait_on_p0();
    s.answer(PERSON, b"y");
    assert_eq!(s.replies(AGENT), [], "the wait runs");
    assert_eq!(s.prompts(PERSON), [] as [String; 0]);
    s.after(Duration::from_millis(u64::from(WAIT_MS) - 1));
    assert_eq!(s.replies(AGENT), [], "timed from the yes");
    s.after(Duration::from_millis(1));
    assert_eq!(s.replies(AGENT), [waited(1, WaitEnd::Timeout, "")]);
    s.after(TIMEOUT);
    assert_eq!(s.replies(AGENT), [], "answered once");
    s.assert_no_prompt();
}

#[test]
fn a_wait_under_request_refused_with_n_never_starts() {
    let mut s = Scene::asking_to_wait_on_p0();
    s.answer(PERSON, b"n");
    let refused = "pane.read denied: the user refused it";
    assert_eq!(s.replies(AGENT), [denied(1, refused)]);
    s.print(0, b"ok\n");
    assert_eq!(s.replies(AGENT), []);
    s.assert_no_prompt();
}

#[test]
fn a_wait_being_asked_about_does_not_hold_the_reader() {
    let wait = ClientMessage::AgentRequest {
        id: 1,
        request: wait_ok(0),
    };
    assert!(!outbox::is_answered(&wait), "a wait is not a counted read");
    let mut s = Scene::asking_to_wait_on_p0();
    s.send(AGENT, 2, AgentRequest::Cancel { id: 1 });
    assert_eq!(s.replies(AGENT), [denied(1, "request cancelled"), done(2)]);
    assert_eq!(s.wire.answers_settled(AGENT), 0, "nothing counted");
    s.assert_no_prompt();
}

/// The scene with `pane.read` allowed, agent 0 having split `%0` to make
/// `%1`, its own, and holding wait 2 on `%0` and wait 3 on `%1`, each pane
/// having printed a line.
fn waiting_on_both() -> Scene {
    let mut s = Scene::new("allow = [\"pane.read\"]");
    s.send(
        AGENT,
        1,
        AgentRequest::SplitPane {
            pane: Some(0),
            axis: flummux_protocol::SplitAxis::LeftRight,
            command: None,
            cwd: None,
            focus: false,
        },
    );
    assert!(s.alive(P1), "split");
    assert_eq!(s.replies(AGENT).len(), 1, "the split answered");
    s.send(AGENT, 2, wait_ok(0));
    s.send(AGENT, 3, wait_ok(P1));
    s.print(0, b"secret\n");
    s.print(P1, b"mine\n");
    assert_eq!(s.replies(AGENT), []);
    s
}

/// Has the state reload the `[agents]` lines `agents`.
fn reload(s: &mut Scene, agents: &str) {
    s.wire.state.handle(StateMsg::ConfigLoaded {
        seq: 0,
        result: Box::new(Ok(loaded_config(config_from(&format!(
            "[agents]\n{agents}\n"
        ))))),
    });
}

#[test]
fn a_reload_that_would_ask_ends_running_waits_without_asking() {
    let mut s = waiting_on_both();
    reload(&mut s, REQUEST_READ);
    let told = s.replies(AGENT);
    assert_eq!(told, [denied(2, NOW_ASKS), denied(3, NOW_ASKS)]);
    assert!(
        !told
            .iter()
            .any(|(_, said)| format!("{said:?}").contains("secret"))
    );
    assert!(
        s.wire.state.floats_on(ClientId(PERSON)).is_empty(),
        "no box"
    );
    s.print(0, b"ok");
    s.print(P1, b"ok");
    assert_eq!(s.replies(AGENT), [], "both ended");
    s.assert_no_prompt();
}

#[test]
fn a_reload_that_asks_about_something_else_keeps_a_wait_on_the_agents_own_pane() {
    let mut s = waiting_on_both();
    reload(&mut s, REQUEST_KILL);
    let not_yours = "pane.read denied: agents may not read a pane they did not create \
                     unless allowed in [agents] allow";
    assert_eq!(s.replies(AGENT), [denied(2, not_yours)]);
    assert!(
        s.wire.state.floats_on(ClientId(PERSON)).is_empty(),
        "no box"
    );
    s.print(P1, b"ok");
    assert_eq!(s.replies(AGENT), [waited(3, WaitEnd::Pattern, "mine\nok")]);
    s.assert_no_prompt();
}

#[test]
fn a_wait_confirmed_after_its_pane_died_ends_exit_at_once() {
    let mut s = Scene::configured(&format!(
        "[options]\nremain-on-exit = \"on\"\n[agents]\n{REQUEST_READ}\n"
    ));
    s.send(AGENT, 1, wait_ok(0));
    assert_eq!(s.prompts(PERSON).len(), 1, "asked");
    s.wire.state.handle(process_exit(PaneId(0)));
    assert_eq!(s.replies(AGENT), [], "still asked");
    s.answer(PERSON, b"y");
    assert_eq!(s.replies(AGENT), [waited(1, WaitEnd::Exited, "")]);
    s.assert_no_prompt();
}
