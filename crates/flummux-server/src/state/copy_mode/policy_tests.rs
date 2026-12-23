//! The agent policy on copy mode: an agent may enter and work copy mode on
//! its own panes, as it may scroll them, and a copy needs what a
//! `set-buffer` of the same text needs.

use flummux_config::InputMode;
use flummux_protocol::Size;

use super::super::harness::{
    Command, Harness, INPUT_BACKLOG, P0, P1, PaneId, Policy, agent, denied_kind, human,
};
use super::tests::{act, acting, acts, enter};
use crate::command::{Actor, CommandError, CommandKind, Outcome};
use crate::copy::{AtCell, CopySearch, SearchDirection, SearchText};
use crate::model::{AgentId, ClientId};
use crate::testing::{capture_info, config_from};

/// Client 1 viewing a person's pane `%0`, with agent 7's own pane `%1`
/// split off it, under the default policy.
fn with_agent_pane() -> Harness {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    assert_eq!(h.agent_split(7, 0), P1);
    h
}

/// Lets agents run `kinds` from now on.
fn allowing(h: &mut Harness, kinds: &[CommandKind]) {
    h.state.config.policy = Policy::with_dangerous(kinds.iter().copied(), InputMode::OwnPanes);
}

/// `%1` in copy mode with its line `text` selected, entered by a person.
fn selecting_on_p1() -> Harness {
    let mut h = with_agent_pane();
    h.state.pane_output(P1, b"text");
    h.run(human(1), enter(P1)).unwrap();
    acts(
        &mut h,
        P1,
        &["history-top", "begin-selection", "end-of-line"],
    );
    h
}

/// The text of the newest automatic buffer and the agent that wrote it.
fn newest(h: &Harness) -> Option<(String, Option<AgentId>)> {
    let buffer = h.state.buffers.newest_automatic()?;
    Some((buffer.text.clone(), buffer.writer))
}

/// Checks that agent 7 may run `make(pane)` on its own pane `%1` and is
/// refused as `pane.scroll` on the person's `%0`, whose cursor stays.
fn assert_allowed_on_own_pane_only(h: &mut Harness, make: fn(PaneId) -> Command) {
    assert!(h.run(agent(7), make(P1)).is_ok());
    let cursor = h.pane(0).copy.as_ref().map(|c| c.cursor());
    let result = h.run(agent(7), make(P0));
    assert_eq!(
        denied_kind(&result),
        Some(CommandKind::ScrollPane),
        "{result:?}"
    );
    assert_eq!(h.pane(0).copy.as_ref().map(|c| c.cursor()), cursor);
}

/// Checks that agent 7 may run `make(pane)` on its own pane, is refused as
/// `pane.scroll` on a person's, and may once `pane.scroll` is allowed.
fn assert_own_panes_only(make: fn(PaneId) -> Command) {
    let mut h = with_agent_pane();
    for pane in [P0, P1] {
        h.run(human(1), enter(pane)).unwrap();
    }
    assert_allowed_on_own_pane_only(&mut h, make);
    allowing(&mut h, &[CommandKind::ScrollPane]);
    assert!(h.run(agent(7), make(P0)).is_ok());
}

#[test]
fn agent_copy_mode_allowed_on_own_pane_denied_on_a_persons_allowed_when_listed() {
    assert_own_panes_only(enter);
}

#[test]
fn agent_copy_mode_action_allowed_on_own_pane_denied_on_a_persons_allowed_when_listed() {
    assert_own_panes_only(|pane| act(pane, "cursor-up"));
}

#[test]
fn agent_copy_mode_at_allowed_on_own_pane_denied_on_a_persons_allowed_when_listed() {
    assert_own_panes_only(|pane| Command::CopyModeAt {
        pane,
        col: 0,
        row: 0,
        then: AtCell::BeginSelection,
    });
}

#[test]
fn agent_copy_mode_on_a_persons_pane_is_denied_before_entering() {
    let mut h = with_agent_pane();
    let result = h.run(agent(7), enter(P0));
    assert_eq!(denied_kind(&result), Some(CommandKind::ScrollPane));
    assert!(h.pane(0).copy.is_none());
}

#[test]
fn agent_copy_is_denied_as_buffer_write_by_default() {
    let mut h = selecting_on_p1();
    let result = h.run(agent(7), act(P1, "copy-selection"));
    assert_eq!(
        denied_kind(&result),
        Some(CommandKind::BufferWrite),
        "{result:?}"
    );
    assert_eq!(h.state.buffers.iter().count(), 0);
    assert!(h.pane(1).copy.is_some());
}

#[test]
fn agent_copy_allowed_when_buffer_write_listed_and_clipboard_needs_its_own() {
    let mut h = selecting_on_p1();
    allowing(&mut h, &[CommandKind::BufferWrite]);
    let copied = h.run(agent(7), act(P1, "copy-selection-no-clear"));
    assert!(
        matches!(copied, Ok(Outcome::CopyModeActed { .. })),
        "{copied:?}"
    );
    assert_eq!(newest(&h), Some(("text".into(), Some(AgentId(7)))));
    let result = h.run(agent(7), acting(P1, "copy-selection", Some(ClientId(1))));
    assert_eq!(denied_kind(&result), Some(CommandKind::ClientClipboard));
}

#[test]
fn agent_append_to_its_own_newest_buffer_is_its_own() {
    let mut h = selecting_on_p1();
    let limit = h.state.config.buffers.limit;
    h.state
        .buffers
        .add("x".into(), Some(AgentId(7)), limit)
        .unwrap();
    let appended = h.run(agent(7), act(P1, "append-selection"));
    assert!(
        matches!(appended, Ok(Outcome::CopyModeActed { .. })),
        "{appended:?}"
    );
    assert_eq!(newest(&h), Some(("xtext".into(), Some(AgentId(7)))));
    acts(&mut h, P1, &["begin-selection"]);
    let result = h.run(agent(7), act(P1, "copy-selection"));
    assert_eq!(denied_kind(&result), Some(CommandKind::BufferWrite));
}

/// A search for `x` going down on `pane`.
fn search_x(pane: PaneId) -> Command {
    Command::CopyModeSearch {
        pane,
        search: CopySearch::New {
            text: SearchText::new("x").unwrap(),
            direction: SearchDirection::Down,
        },
        count: 1,
    }
}

/// `with_agent_pane` with `x` printed in both panes and both in copy mode.
fn searchable() -> Harness {
    let mut h = with_agent_pane();
    for pane in [P0, P1] {
        h.state.pane_output(pane, b"x");
        h.run(human(1), enter(pane)).unwrap();
    }
    h
}

#[test]
fn agent_search_allowed_on_own_pane_denied_on_a_persons() {
    let mut h = searchable();
    assert_allowed_on_own_pane_only(&mut h, search_x);
    assert!(h.pane(0).last_search.is_none());
}

/// Checks that agent 7 is refused `cmd` as `kind`.
fn assert_agent_denied(h: &mut Harness, cmd: Command, kind: CommandKind) {
    let result = h.run(agent(7), cmd);
    assert_eq!(denied_kind(&result), Some(kind), "{result:?}");
}

#[test]
fn agent_search_of_a_persons_pane_also_needs_pane_read() {
    let mut h = searchable();
    allowing(&mut h, &[CommandKind::ScrollPane]);
    assert_agent_denied(&mut h, search_x(P0), CommandKind::CapturePane);
    assert!(h.pane(0).last_search.is_none());
    allowing(&mut h, &[CommandKind::ScrollPane, CommandKind::CapturePane]);
    assert!(h.run(agent(7), search_x(P0)).is_ok());
}

#[test]
fn denying_pane_read_refuses_a_search_on_the_agents_own_pane() {
    let mut h = searchable();
    h.state.config.policy = config_from("[agents]\ndeny = [\"pane.read\"]\n").policy;
    assert_agent_denied(&mut h, search_x(P1), CommandKind::CapturePane);
}

/// What a person searches agent 7's pane `%1` for in the tests of whose
/// search an agent may repeat.
const PHRASE: &str = "hunter2";

/// A search for `text` going down on `pane`.
fn searching(pane: PaneId, text: &str) -> Command {
    Command::CopyModeSearch {
        pane,
        search: CopySearch::New {
            text: SearchText::new(text).unwrap(),
            direction: SearchDirection::Down,
        },
        count: 1,
    }
}

/// `search` repeated once on `%1`.
fn repeating(search: CopySearch) -> Command {
    Command::CopyModeSearch {
        pane: P1,
        search,
        count: 1,
    }
}

/// Client 1 viewing `%0` at 200x24 with a history of 30,000 lines, and
/// agent 7's own pane `%1` split off it, in copy mode at the top after it
/// printed `output`.
fn agent_pane_printing(output: &[u8]) -> Harness {
    let config = config_from("[options]\nhistory-limit = 30000\n");
    let (mut h, _rx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(200, 24));
    assert_eq!(h.agent_split(7, 0), P1);
    h.state.pane_output(P1, output);
    h.run(human(1), enter(P1)).unwrap();
    acts(&mut h, P1, &["history-top"]);
    h
}

/// Checks that `agent` repeating the search on `%1` either way is refused
/// as if none were remembered, and that neither its error nor the audit
/// lines it logs hold [`PHRASE`]; the cursor stays where it was.
fn assert_repeat_refused(h: &mut Harness, agent_actor: &Actor) {
    let cursor = h.pane(1).copy.as_ref().map(|c| c.cursor());
    for search in [CopySearch::Again, CopySearch::Reverse] {
        let (result, lines) = capture_info(|| h.run(*agent_actor, repeating(search)));
        assert!(matches!(result, Err(CommandError::NoSearch)), "{result:?}");
        let said = result.unwrap_err().to_string();
        assert!(!said.contains(PHRASE), "{said}");
        assert!(lines.iter().all(|l| !l.contains(PHRASE)), "{lines:?}");
        assert!(
            lines.iter().any(|l| l.contains("no search to repeat")),
            "{lines:?}"
        );
    }
    assert_eq!(h.pane(1).copy.as_ref().map(|c| c.cursor()), cursor);
}

/// A person's search for [`PHRASE`] on `%1` after it printed `output`,
/// which `ended` must accept, leaving agent 7's repeat of it refused.
fn person_searched(output: &[u8], ended: fn(&Result<Outcome, CommandError>) -> bool) -> Harness {
    let mut h = agent_pane_printing(output);
    let result = h.run(human(1), searching(P1, PHRASE));
    assert!(ended(&result), "{result:?}");
    assert_repeat_refused(&mut h, &agent(7));
    h
}

#[test]
fn agent_may_not_repeat_a_persons_search_that_found_nothing() {
    person_searched(b"x", |r| matches!(r, Err(CommandError::SearchNotFound(_))));
}

#[test]
fn agent_may_not_repeat_a_persons_search_that_stopped_part_way() {
    let line = format!("{}\r\n", "x".repeat(90));
    person_searched(line.repeat(25_000).as_bytes(), |r| {
        matches!(r, Err(CommandError::SearchStopped(_)))
    });
}

#[test]
fn agent_may_not_repeat_a_persons_search_that_found_a_match() {
    let output = format!("a {PHRASE}\r\n{PHRASE}");
    let mut h = person_searched(output.as_bytes(), Result::is_ok);
    acts(&mut h, P1, &["cancel"]);
    h.run(human(1), enter(P1)).unwrap();
    assert_repeat_refused(&mut h, &agent(7));
}

#[test]
fn agent_repeats_its_own_search_and_a_person_repeats_any() {
    let mut h = agent_pane_printing(b"one\r\ntwo one");
    let err = h.run(agent(7), searching(P1, "zzz")).unwrap_err();
    assert_eq!(err.to_string(), "no match for \"zzz\"", "its own phrase");
    h.run(agent(7), searching(P1, "one")).unwrap();
    h.run(agent(7), repeating(CopySearch::Again)).unwrap();
    let at = |h: &Harness| {
        h.pane(1)
            .copy
            .as_ref()
            .map(|c| (c.cursor().line, c.cursor().col))
    };
    assert_eq!(at(&h), Some((0, 0)));
    h.run(human(1), repeating(CopySearch::Again)).unwrap();
    assert_eq!(at(&h), Some((1, 4)), "a person's n after an agent's search");
    allowing(&mut h, &[CommandKind::ScrollPane, CommandKind::CapturePane]);
    h.run(agent(8), searching(P1, PHRASE)).unwrap_err();
    assert_repeat_refused(&mut h, &agent(7));
    h.run(agent(7), searching(P1, "one")).unwrap();
    let before = at(&h);
    let err = h.run(agent(8), repeating(CopySearch::Again));
    assert!(matches!(err, Err(CommandError::NoSearch)), "{err:?}");
    assert_eq!(at(&h), before);
}

#[test]
fn agent_copies_a_match_of_its_own_search_and_of_no_other() {
    let mut h = agent_pane_printing(format!("a {PHRASE}").as_bytes());
    allowing(&mut h, &[CommandKind::BufferWrite]);
    h.run(human(1), searching(P1, PHRASE)).unwrap();
    let nothing = Outcome::CopyModeActed {
        buffer: None,
        clipboard: false,
        left: false,
    };
    for name in ["copy-selection", "append-selection"] {
        let (result, lines) = capture_info(|| h.run(agent(7), act(P1, name)));
        assert_eq!(result.ok(), Some(nothing.clone()), "{name}");
        assert!(lines.iter().all(|l| !l.contains(PHRASE)), "{lines:?}");
    }
    assert_eq!(newest(&h), None);
    h.run(agent(7), searching(P1, PHRASE)).unwrap();
    h.run(agent(7), act(P1, "copy-selection")).unwrap();
    assert_eq!(newest(&h), Some((PHRASE.into(), Some(AgentId(7)))));
}
