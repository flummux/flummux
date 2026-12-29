//! Tests of `choose-tree -A`, the list of the panes an agent runs in.

use flummux_protocol::ReportedState::{Idle, Waiting, Working};

use super::*;
use crate::floating::ANSWER_GUARD;
use crate::state::tree::tests::mouse::{LEFT, MOUSE_ON, report};

/// Binds `prefix A` to the list.
const BOUND: &str = "[bindings]\nA = \"choose-tree -A\"\n";
/// What a list whose lines are only pane ids opens with.
pub(super) const IDS: [&str; 3] = ["-A", "-F", "#{pane_id}"];
const SECOND: Duration = Duration::from_secs(1);

/// Connects client `n` as an agent called `name`, started in `%pane`.
pub(super) fn joins(h: &mut Harness, n: u64, pane: u32, name: &str) -> OutboxReceiver {
    let rx = h.client(n, 80, 24);
    h.state
        .register_agent(ClientId(n), Some(pane), Some(name.to_owned()))
        .unwrap();
    rx
}

/// `toml` run on [`two_sessions_with`], with agent 12 waiting in `%2` and
/// agent 13 working in `%3`. The receivers are client 1's outbox and the
/// agents'.
pub(super) fn two_agents(toml: &str) -> (Harness, OutboxReceiver, [OutboxReceiver; 2]) {
    let (mut h, rx) = two_sessions_with(toml);
    let agents = [h.agent_in(12, 2, Waiting), h.agent_in(13, 3, Working)];
    (h, rx, agents)
}

/// [`two_agents`] under a list drawn with `%2` above `%3`, which have changed
/// places since.
fn two_agents_swapped(toml: &str) -> (Harness, OutboxReceiver, [OutboxReceiver; 2]) {
    let (mut h, rx, agents) = two_agents(toml);
    open(&mut h, 1, &IDS);
    h.state.render_dirty();
    h.report(13, Waiting);
    h.report(12, Working);
    (h, rx, agents)
}

/// [`two_agents`] under a list drawn with `%2` selected, whose choice kills
/// the pane, after the agent in `%2` has left.
fn selected_agent_left() -> (Harness, OutboxReceiver, [OutboxReceiver; 2]) {
    let (mut h, rx, agents) = two_agents("");
    open(&mut h, 1, &["-A", "kill-pane -t '%%'"]);
    h.state.render_dirty();
    h.state.remove_client(ClientId(12));
    (h, rx, agents)
}

/// The pane client 1 is looking at.
pub(super) fn active_pane(h: &Harness) -> PaneId {
    h.state.focus(ClientId(1)).unwrap().pane
}

/// Whether client 1 has a tree or a list on its screen.
pub(super) fn is_open(h: &Harness) -> bool {
    h.state.clients[&ClientId(1)].boxes.shows_tree()
}

/// The lines on `screen`, which `count` of its body rows hold.
#[track_caller]
pub(super) fn listed(screen: &Painted, count: usize) -> Vec<String> {
    let mut lines = body(screen);
    let rest = lines.split_off(count);
    assert!(rest.iter().all(String::is_empty), "{rest:?}");
    lines
}

#[test]
fn lines_show_state_time_agent_and_place() {
    let (mut h, mut rx) = two_sessions();
    let _codex = joins(&mut h, 12, 2, "codex");
    h.report(12, Working);
    h.report(12, Idle);
    h.clock.advance(8 * 60 * SECOND);
    let _claude = joins(&mut h, 13, 3, "claude");
    h.report(13, Waiting);
    h.clock.advance(4 * 60 * SECOND);
    let screen = painted(&mut h, &mut rx, &["-A"]);
    assert_eq!(
        listed(&screen, 2),
        [
            "(0) waiting      4m  claude        b:0.0",
            "(1) finished    12m  codex         a:1.0",
        ]
    );
}

#[test]
fn the_most_urgent_state_comes_first() {
    let (mut h, mut rx) = two_sessions();
    h.new_window(1, false);
    let _agents = [
        h.agent_in(10, 0, Working),
        h.agent_in(11, 1, Idle),
        h.agent_in(12, 2, Working),
        h.agent_in(13, 3, Waiting),
        joins(&mut h, 14, 4, "new"),
    ];
    h.report(12, Idle);
    let format = "#{pane_id} #{pane_agent_state}";
    let screen = painted(&mut h, &mut rx, &["-A", "-F", format]);
    assert_eq!(
        listed(&screen, 5),
        [
            "(0) %3 waiting",
            "(1) %2 finished",
            "(2) %0 working",
            "(3) %1 idle",
            "(4) %4 unknown",
        ]
    );
}

#[test]
fn the_longest_in_a_state_comes_first_then_the_lower_pane() {
    let (mut h, mut rx) = two_sessions();
    let _first = h.agent_in(13, 3, Waiting);
    h.clock.advance(SECOND);
    let _then = [h.agent_in(12, 2, Waiting), h.agent_in(11, 1, Waiting)];
    let screen = painted(&mut h, &mut rx, &IDS);
    assert_eq!(listed(&screen, 3), ["(0) %3", "(1) %1", "(2) %2"]);
}

#[test]
fn the_list_follows_changes_and_keeps_its_selection() {
    let (mut h, mut rx, _agents) = two_agents("");
    let mut screen = painted(&mut h, &mut rx, &IDS);
    h.input(1, b"j");
    h.clock.advance(SECOND);
    h.report(12, Working);
    screen.take(&mut rx, &mut h);
    assert_eq!(listed(&screen, 2), ["(0) %3", "(1) %2"]);
    assert_eq!(selected_at(&mut h), 0);
    let _new = h.agent_in(11, 1, Waiting);
    screen.take(&mut rx, &mut h);
    assert_eq!(listed(&screen, 3), ["(0) %1", "(1) %3", "(2) %2"]);
    assert_eq!(selected_at(&mut h), 1);
    assert!(reversed(&screen, 1));
}

/// Lets a minute pass and asserts that client 1, whose outbox is `rx`, is sent
/// no frame.
pub(super) fn assert_a_minute_draws_nothing(h: &mut Harness, rx: &mut OutboxReceiver) {
    h.clock.advance(60 * SECOND);
    assert_no_frame(h, rx);
}

#[test]
fn time_alone_draws_nothing() {
    let (mut h, mut rx, _agents) = two_agents("");
    painted(&mut h, &mut rx, &["-A"]);
    assert_a_minute_draws_nothing(&mut h, &mut rx);
}

#[test]
fn the_list_opens_on_the_active_pane_or_the_first_line() {
    let (mut h, mut rx, _agents) = two_agents("");
    painted(&mut h, &mut rx, &IDS);
    assert_eq!(selected_at(&mut h), 0);
    let _here = h.agent_in(10, 0, Working);
    let screen = painted(&mut h, &mut rx, &IDS);
    assert_eq!(listed(&screen, 3), ["(0) %2", "(1) %0", "(2) %3"]);
    assert_eq!(selected_at(&mut h), 1);
}

#[test]
fn without_an_agent_in_a_pane_nothing_opens() {
    let (mut h, _rx) = two_sessions_with(BOUND);
    let _outside = h.client(12, 80, 24);
    h.state.register_agent(ClientId(12), None, None).unwrap();
    open(&mut h, 1, &[]);
    h.input(1, b"\x02A");
    let up = h.state.clients[&ClientId(1)].boxes.shown_tree();
    let tree = up.and_then(|up| up.float.tree()).unwrap();
    assert!(!tree.options.agents, "the tree that was open stays");
    let shown = h.shown(1);
    assert_eq!(shown.as_deref(), Some("no agent is running in a pane"));
}

#[test]
fn choosing_goes_to_a_pane_in_another_session() {
    let (mut h, _rx, _agents) = two_agents("");
    open(&mut h, 1, &["-A"]);
    h.input(1, b"j\r");
    let focus = h.state.focus(ClientId(1)).unwrap();
    assert_eq!((focus.session, focus.pane), (SessionId(1), PaneId(3)));
    assert!(!is_open(&h));
}

#[test]
fn a_template_runs_on_the_chosen_pane() {
    let (mut h, _rx, _agents) = two_agents("");
    open(&mut h, 1, &["-A", "kill-pane -t '%%'"]);
    h.input(1, b"1");
    assert_eq!(h.state.locate(PaneId(3)), None);
    assert!(h.state.locate(PaneId(2)).is_some());
}

#[test]
fn a_shortcut_chooses_the_line_that_was_drawn() {
    let (mut h, _rx, _agents) = two_agents_swapped("");
    h.input(1, b"1");
    assert_eq!(active_pane(&h), PaneId(3));
}

#[test]
fn a_click_selects_the_line_that_was_drawn() {
    let (mut h, _rx, _agents) = two_agents_swapped(MOUSE_ON);
    report(&mut h, LEFT, 5, 3);
    h.input(1, b"\r");
    assert_eq!(active_pane(&h), PaneId(3));
}

#[test]
fn enter_acts_on_the_drawn_line_when_its_agent_has_left() {
    let (mut h, _rx, _agents) = selected_agent_left();
    h.input(1, b"\r");
    assert_eq!(h.state.locate(PaneId(2)), None);
    assert!(h.state.locate(PaneId(3)).is_some());
}

#[test]
fn choosing_a_pane_that_closed_moves_nothing() {
    let (mut h, _rx, _agents) = two_agents("");
    open(&mut h, 1, &["-A"]);
    h.state.render_dirty();
    h.run(human(1), Command::KillPane { pane: PaneId(2) })
        .unwrap();
    h.input(1, b"\r");
    assert_eq!(active_pane(&h), PaneId(0));
    assert_eq!(h.shown(1).as_deref(), Some("can't find pane: %2"));
}

#[test]
fn keys_typed_behind_the_opening_key_reach_the_list() {
    let (mut h, _rx, _agents) = two_agents(BOUND);
    h.input(1, b"\x02A\r");
    assert_eq!(active_pane(&h), PaneId(2));
}

#[test]
fn a_line_that_moves_out_of_sight_is_scrolled_to() {
    let (mut h, mut rx) = two_sessions();
    let _agents = [0, 1, 2, 3].map(|pane| h.agent_in(10 + u64::from(pane), pane, Working));
    h.resize(1, Size::new(80, 5)).unwrap();
    let mut screen = painted(&mut h, &mut rx, &IDS);
    h.input(1, b"G");
    screen.take(&mut rx, &mut h);
    assert_eq!(body(&screen), ["(1) %1", "(2) %2", "(3) %3"]);
    h.report(13, Waiting);
    screen.take(&mut rx, &mut h);
    assert_eq!(selected_at(&mut h), 0);
    assert_eq!(body(&screen), ["(0) %3", "(1) %0", "(2) %1"]);
    assert!(reversed(&screen, 0));
}

#[test]
fn a_state_redraws_the_list_and_no_other_tree() {
    assert_only_the_tree_that_reads_it_is_drawn(
        &IDS,
        |h| h.state.pane_mut(PaneId(3)).unwrap().agent = Some(PaneAgent::new(0)),
        |h| {
            let pane = h.state.pane_mut(PaneId(3)).unwrap();
            let agent = pane.agent.as_mut().unwrap();
            agent.report(Waiting);
            agent.settle(false, false, 0);
        },
    );
}

#[test]
fn enter_just_after_the_selected_agent_left_chooses_no_other_pane() {
    let (mut h, _rx, _agents) = selected_agent_left();
    h.state.render_dirty();
    h.input(1, b"\r");
    for pane in [2, 3] {
        assert!(h.state.locate(PaneId(pane)).is_some(), "%{pane}");
    }
    h.clock.advance(ANSWER_GUARD);
    h.input(1, b"\r");
    assert!(h.state.locate(PaneId(2)).is_some());
    assert_eq!(h.state.locate(PaneId(3)), None, "the line now selected");
}

#[test]
fn a_line_that_only_moves_does_not_pause_the_list() {
    let (mut h, _rx, _agents) = two_agents("");
    open(&mut h, 1, &IDS);
    h.input(1, b"j");
    h.report(13, Waiting);
    h.report(12, Working);
    h.state.render_dirty();
    assert_eq!(selected_at(&mut h), 0);
    h.input(1, b"\r");
    assert_eq!(active_pane(&h), PaneId(3));
}

#[test]
fn a_list_that_empties_stays_and_says_so() {
    for open_list in [open, open_showing] {
        let (mut h, mut rx, _agents) = two_agents("");
        open_list(&mut h, 1, &IDS);
        let mut screen = paint(&mut h, &mut rx);
        for agent in [12, 13] {
            h.state.remove_client(ClientId(agent));
        }
        screen.take(&mut rx, &mut h);
        assert_eq!(listed(&screen, 1), ["no agent is running in a pane"]);
        h.input(1, b"j\r");
        assert!(is_open(&h));
        assert_eq!(active_pane(&h), PaneId(0));
        let _new = joins(&mut h, 14, 1, "codex");
        screen.take(&mut rx, &mut h);
        assert_eq!(body(&screen)[0], "(0) %1");
        h.clock.advance(ANSWER_GUARD);
        h.input(1, b"\r");
        assert_eq!(active_pane(&h), PaneId(1));
    }
}

#[test]
fn q_closes_an_empty_list() {
    let (mut h, _rx, agents) = two_agents("");
    open(&mut h, 1, &["-A"]);
    for agent in [12, 13] {
        h.state.remove_client(ClientId(agent));
    }
    drop(agents);
    h.state.render_dirty();
    h.clock.advance(ANSWER_GUARD);
    h.input(1, b"q");
    assert!(!is_open(&h));
}
