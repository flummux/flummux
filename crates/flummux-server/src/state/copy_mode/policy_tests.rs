//! The agent policy on copy mode: an agent may enter and work copy mode on
//! its own panes, as it may scroll them, and a copy needs what a
//! `set-buffer` of the same text needs.

use flummux_config::InputMode;

use super::super::harness::{
    Command, Harness, INPUT_BACKLOG, P0, P1, PaneId, Policy, agent, denied_kind, human,
};
use super::tests::{act, acting, acts, enter};
use crate::command::{CommandKind, Outcome};
use crate::copy::{AtCell, CopySearch, SearchDirection, SearchText};
use crate::model::{AgentId, ClientId};
use crate::testing::config_from;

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
