//! Tests of choosing a line in a tree: going to it, or running a template
//! on it, as whoever opened the tree.

use flummux_protocol::Size;

use super::{selected, trees};
use crate::bindings::Template;
use crate::command::{Actor, Axis, Command, tree_options};
use crate::model::{ClientId, PaneId, SessionId, WindowId};
use crate::outbox::OutboxReceiver;
use crate::settings::ServerConfig;
use crate::state::harness::{Harness, INPUT_BACKLOG, agent, human};
use crate::testing::{config_from, test_config};

/// Client 1 viewing `a` (`$0`): `@0` split into `%0` and `%1`, and `@1`
/// with `%2`; and session `b` (`$1`), `@2` with `%3`. Its tree, once open,
/// has the lines `$0 @0 %0 %1 @1 %2 $1 @2 %3`.
pub(super) fn two_sessions(config: ServerConfig) -> (Harness, OutboxReceiver) {
    let (mut h, rx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24));
    h.split(0, Axis::LeftRight, false);
    h.new_window(0, false);
    h.create(Some("b"));
    (h, rx)
}

/// Opens a tree on client 1 as `actor`, running `template` on a choice.
pub(super) fn open(h: &mut Harness, actor: Actor, template: Option<&str>) {
    let template = template.map(|text| Template::parse(text, None).unwrap());
    let cmd = Command::ChooseTree {
        client: ClientId(1),
        options: tree_options(template),
    };
    h.run(actor, cmd).unwrap();
}

/// [`two_sessions`] after client 1 typed `keys` into a tree it opened.
fn typed_into_a_tree(keys: &[u8]) -> (Harness, OutboxReceiver) {
    let (mut h, rx) = two_sessions(test_config());
    open(&mut h, human(1), None);
    h.input(1, keys);
    (h, rx)
}

/// What client 1 is attached to and looking at.
pub(super) fn looking_at(h: &Harness) -> (SessionId, WindowId, PaneId) {
    let focus = h.state.focus(ClientId(1)).unwrap();
    (focus.session, focus.window, focus.pane)
}

#[test]
fn enter_on_another_window_selects_it() {
    let (h, _rx) = typed_into_a_tree(b"jj\r");
    assert_eq!(trees(&h), 0);
    assert_eq!(looking_at(&h), (SessionId(0), WindowId(1), PaneId(2)));
}

#[test]
fn enter_on_a_pane_selects_window_and_pane() {
    let (mut h, _rx) = typed_into_a_tree(b"j\r");
    assert_eq!(looking_at(&h), (SessionId(0), WindowId(0), PaneId(1)));
    open(&mut h, human(1), None);
    h.input(1, b"jj\r");
    assert_eq!(looking_at(&h), (SessionId(0), WindowId(1), PaneId(2)));
}

#[test]
fn enter_on_another_session_switches_to_it() {
    let (h, _rx) = typed_into_a_tree(b"jjjjjj\r");
    assert_eq!(looking_at(&h), (SessionId(1), WindowId(2), PaneId(3)));
}

#[test]
fn choosing_where_the_client_is_changes_nothing() {
    let (mut h, _rx) = two_sessions(test_config());
    let observed = |h: &Harness| {
        (
            h.window_focus(0),
            h.focus_of(0),
            h.requests(0),
            h.state.clients[&ClientId(1)].attached,
        )
    };
    h.human_selects(1);
    h.human_selects(0);
    let before = observed(&h);
    open(&mut h, human(1), None);
    h.input(1, b"\r");
    assert_eq!(trees(&h), 0);
    assert_eq!(observed(&h), before);
    assert_eq!(h.shown(1), None);
}

#[test]
fn a_shortcut_chooses_at_once() {
    let (h, _rx) = typed_into_a_tree(b"3");
    assert_eq!(trees(&h), 0);
    assert_eq!(looking_at(&h), (SessionId(0), WindowId(0), PaneId(1)));
}

#[test]
fn a_template_runs_with_the_chosen_id() {
    let (mut h, _rx) = two_sessions(test_config());
    open(&mut h, human(1), Some("kill-pane -t '%%'"));
    h.input(1, b"3");
    assert_eq!(h.state.locate(PaneId(1)), None);
    assert!(h.state.locate(PaneId(0)).is_some());
}

#[test]
fn a_template_with_nothing_to_run_does_nothing() {
    let (mut h, _rx) = two_sessions(test_config());
    open(&mut h, human(1), Some("send-prefix -2"));
    h.input(1, b"3");
    assert_eq!(trees(&h), 0);
    assert_eq!(h.shown(1), None);
}

#[test]
fn a_failing_choice_shows_in_a_message() {
    let (mut h, _rx) = two_sessions(test_config());
    open(&mut h, human(1), Some("rename-session -t '%%' a"));
    h.input(1, b"6");
    assert_eq!(trees(&h), 0);
    assert_eq!(h.shown(1).as_deref(), Some("duplicate session: a"));
    assert_eq!(h.session(1).name, "b");
}

#[test]
fn a_command_line_tree_chooses_as_the_person() {
    let (mut h, _rx) = two_sessions(test_config());
    let _cli = h.client(2, 80, 24);
    open(&mut h, human(2), Some("kill-pane -t '%%'"));
    h.input(1, b"3");
    assert_eq!(h.state.locate(PaneId(1)), None);
}

#[test]
fn an_agents_tree_chooses_as_the_agent() {
    let config = config_from("[agents]\nallow = [\"client.message\"]\n");
    let (mut h, _rx) = two_sessions(config);
    open(&mut h, agent(7), Some("kill-pane -t '%%'"));
    h.input(1, b"3");
    assert!(
        h.state.locate(PaneId(1)).is_some(),
        "the agent may not kill it"
    );
    assert!(h.shown(1).unwrap().contains("pane.kill"));
}

#[test]
fn a_switch_client_template_goes_to_a_chosen_session_only() {
    let (mut h, _rx) = two_sessions(test_config());
    open(&mut h, human(1), Some("switch-client -t '%%'"));
    h.input(1, b"4");
    assert_eq!(looking_at(&h).0, SessionId(0));
    assert_eq!(h.shown(1).as_deref(), Some("can't find session: @1"));
    open(&mut h, human(1), Some("switch-client -t '%%'"));
    h.input(1, b"6");
    assert_eq!(looking_at(&h).0, SessionId(1));
}

#[test]
fn an_agents_template_moves_the_client_only_with_client_attach() {
    for (kind, shown) in [
        (None, 0),
        (Some("client.switch"), 0),
        (Some("client.attach"), 1),
    ] {
        let allow: Vec<&str> = ["client.message"].into_iter().chain(kind).collect();
        let (mut h, _rx) = two_sessions(config_from(&format!("[agents]\nallow = {allow:?}\n")));
        open(&mut h, agent(7), Some("switch-client -t '%%'"));
        h.input(1, b"6");
        assert_eq!(looking_at(&h).0, SessionId(shown), "{kind:?}");
    }
}

/// Types `reads` into a prompt to rename `@0` over a tree whose choice opens
/// a window, on a screen with room for two lines of the name. Asserts that
/// the tree chose nothing, and gives back what `@0` is called.
fn renamed_over_a_tree(reads: &[&[u8]]) -> String {
    let (mut h, _rx) = two_sessions(test_config());
    open(&mut h, human(1), Some("new-window"));
    h.resize(1, Size::new(20, 4)).unwrap();
    let line = selected(&mut h);
    h.input(1, b"\x02,");
    for read in reads {
        h.input(1, read);
    }
    assert_eq!(h.state.floats_on(ClientId(1)).len(), 1, "the prompt ended");
    assert_eq!(trees(&h), 1, "the tree chose nothing");
    assert_eq!(selected(&mut h), line);
    assert_eq!(h.session(0).windows.len(), 2, "its template did not run");
    h.window_of(0).name.clone()
}

#[test]
fn a_name_too_long_for_its_prompt_never_reaches_the_tree_under_it() {
    let long = "j".repeat(60);
    let in_one_read = renamed_over_a_tree(&[format!("{long}\r").as_bytes()]);
    let two_lines = format!("sh{}", "j".repeat(26));
    assert_eq!(in_one_read, two_lines, "what fitted");
    let apart = renamed_over_a_tree(&[long.as_bytes(), b"\r"]);
    assert_eq!(apart, two_lines, "what fitted");
}

#[test]
fn an_agents_template_detaches_a_sessions_clients_only_with_client_detach() {
    for (allow, attached) in [
        (&["client.message"][..], [true, true]),
        (&["client.message", "client.detach"], [false, false]),
    ] {
        let (mut h, _rx) = two_sessions(config_from(&format!("[agents]\nallow = {allow:?}\n")));
        let _two = h.client(2, 80, 24);
        h.attach(2, Some("$0")).unwrap();
        open(&mut h, agent(7), Some("detach-client -s '%%'"));
        h.input(1, b"0");
        let shows = |n| h.state.focus(ClientId(n)).is_some();
        assert_eq!([1, 2].map(shows), attached, "{allow:?}");
    }
}
