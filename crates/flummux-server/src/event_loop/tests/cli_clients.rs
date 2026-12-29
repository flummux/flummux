//! Which client a command line acts on when several are attached.

use flummux_protocol::{AgentReply, AgentRequest, ReportedState};

use super::wire::Wire;
use super::*;
use crate::testing::config_from;

/// Clients 1 and 2 attached to `w` (`$0`, pane 0), client 2 connected last
/// though client 1 typed last; client 3 attached to `b` (`$1`, pane 1);
/// client 4 runs command lines. Nothing is left queued.
fn viewers() -> Wire {
    let mut wire = Wire::connect(test_config(), INPUT_BACKLOG, 4);
    wire.request(1, new_session(true));
    wire.request(4, new_detached("b"));
    wire.state.start_queued_panes();
    wire.request(2, attach_session("w", SIZE));
    wire.request(3, attach_session("b", SIZE));
    wire.request(1, ClientMessage::Input(b"x".to_vec()));
    wire.state.render_dirty();
    for n in 1..=4 {
        wire.queued(n);
    }
    wire
}

/// [`viewers`] with `destroy-unattached` on for `w`.
fn viewers_of_a_session_that_ends_with_them() -> Wire {
    let mut wire = viewers();
    let on = ["set-option", "destroy-unattached", "on"];
    assert_eq!(wire.run(4, &on, Some(0)), None);
    wire
}

/// The sessions clients 1, 2 and 3 show.
fn shown_sessions(wire: &Wire) -> [Option<u32>; 3] {
    [1, 2, 3].map(|n| wire.state.focus(ClientId(n)).map(|focus| focus.session.0))
}

/// Connects client `n`, the next one, as an agent started in `%pane`, and
/// has it wait for the person from now, a second before anything that comes
/// after.
fn waits(wire: &mut Wire, n: u64, pane: u32) {
    wire.join(n);
    wire.hello(n, Some(pane));
    wire.queued(n);
    let state = ReportedState::Waiting;
    let told = wire.ask(n, 1, AgentRequest::ReportState { state });
    assert!(matches!(told, Ok(AgentReply::Done)), "{told:?}");
    wire.clock.advance(Duration::from_secs(1));
}

#[test]
fn next_agent_moves_the_client_used_last_on_the_panes_session() {
    let mut wire = viewers();
    waits(&mut wire, 5, 1);
    assert_eq!(wire.run(4, &["next-agent"], Some(0)), None);
    assert_eq!(shown_sessions(&wire), [Some(1), Some(0), Some(1)]);
}

#[test]
fn next_agent_goes_on_from_the_pane_the_client_shows() {
    let mut wire = viewers();
    wire.request(1, ClientMessage::Input(b"\x02c".to_vec()));
    wire.state.start_queued_panes();
    for (n, pane) in [(5, 0), (6, 2), (7, 1)] {
        waits(&mut wire, n, pane);
    }
    assert_eq!(wire.run(4, &["next-agent"], Some(0)), None);
    let shown = wire.state.focus(ClientId(1)).map(|focus| focus.pane);
    assert_eq!(
        shown,
        Some(PaneId(1)),
        "the one after %2, which client 1 showed"
    );
}

#[test]
fn next_agent_with_none_waiting_fails_and_moves_nothing() {
    let mut wire = viewers();
    let error = wire.run(4, &["next-agent"], Some(0));
    assert_eq!(error.as_deref(), Some("no agent is waiting"));
    assert_eq!(shown_sessions(&wire), [Some(0), Some(0), Some(1)]);
}

#[test]
fn choose_tree_a_with_no_agent_fails() {
    let error = viewers().run(4, &["choose-tree", "-A"], Some(0));
    assert_eq!(error.as_deref(), Some("no agent is running in a pane"));
}

#[test]
fn switch_client_moves_the_client_used_last_on_the_panes_session() {
    let mut wire = viewers();
    let to_b = ["switch-client", "-t", "b"];
    assert_eq!(wire.run(4, &to_b, Some(0)), None);
    assert_eq!(shown_sessions(&wire), [Some(1), Some(0), Some(1)]);
    wire.state.render_dirty();
    let told = wire.queued(3);
    assert!(told.is_empty(), "client 3 was on b already: {told:?}");
    assert_eq!(wire.run(4, &to_b, Some(0)), None);
    assert_eq!(shown_sessions(&wire), [Some(1), Some(1), Some(1)]);
    let none_left = wire.run(4, &to_b, Some(0));
    assert_eq!(none_left.as_deref(), Some("no client attached"));
}

#[test]
fn switch_client_without_a_pane_moves_a_client_of_the_latest_session() {
    let mut wire = viewers();
    assert_eq!(wire.run(4, &["switchc", "-t", "w"], None), None);
    assert_eq!(
        shown_sessions(&wire),
        [Some(0); 3],
        "b was attached to last"
    );
}

#[test]
fn switch_client_to_the_session_shown_draws_nothing() {
    let mut wire = viewers();
    assert_eq!(wire.run(4, &["switch-client", "-t", "w"], Some(0)), None);
    wire.state.render_dirty();
    assert_eq!(shown_sessions(&wire), [Some(0), Some(0), Some(1)]);
    for n in [1, 2] {
        let told = wire.queued(n);
        assert!(told.is_empty(), "client {n}: {told:?}");
    }
}

#[test]
fn switch_client_to_the_session_shown_makes_it_the_session_used_last() {
    let mut wire = viewers();
    assert_eq!(wire.run(4, &["switch-client", "-t", "w"], Some(0)), None);
    assert_eq!(wire.run(4, &["switch-client", "-t", "b"], None), None);
    let shown = [Some(1), Some(0), Some(1)];
    assert_eq!(shown_sessions(&wire), shown, "a client of w moved");
}

#[test]
fn switch_client_names_a_missing_session_before_a_missing_client() {
    let mut wire = viewers();
    wire.request(3, ClientMessage::Input(b"\x02d".to_vec()));
    for (target, error) in [
        ("zz", "can't find session: zz"),
        ("$9", "can't find session: $9"),
        ("w", "no client attached"),
    ] {
        let line = ["switch-client", "-t", target];
        assert_eq!(wire.run(4, &line, Some(1)).as_deref(), Some(error));
    }
    let missing = wire.run(4, &["switch-client", "-t", "zz"], Some(0));
    assert_eq!(missing.as_deref(), Some("can't find session: zz"));
    assert_eq!(shown_sessions(&wire), [Some(0), Some(0), None]);
}

#[test]
fn switch_client_ends_a_destroy_unattached_session_when_its_last_client_leaves() {
    let mut wire = viewers_of_a_session_that_ends_with_them();
    let w_alive = |wire: &Wire| wire.state.focus_of_pane(PaneId(0)).is_some();
    let to_b = ["switch-client", "-t", "b"];
    assert_eq!(wire.run(4, &to_b, Some(0)), None);
    assert!(w_alive(&wire), "client 2 still shows w");
    assert_eq!(wire.run(4, &["switch-client", "-t", "w"], Some(0)), None);
    assert!(
        w_alive(&wire),
        "switching to the session shown ends nothing"
    );
    assert_eq!(wire.run(4, &to_b, Some(0)), None);
    assert!(!w_alive(&wire));
    assert_eq!(shown_sessions(&wire), [Some(1); 3]);
    wire.state.render_dirty();
    for n in [1, 2] {
        let told = wire.queued(n);
        let detached = |msg: &ServerMessage| matches!(msg, ServerMessage::Detached { .. });
        assert!(!told.iter().any(detached), "client {n}: {told:?}");
    }
}

/// `detach-client` with `args`, run by client 4 in `pane`: its error, if any.
fn detach(wire: &mut Wire, args: &[&str], pane: u32) -> Option<String> {
    let line: Vec<&str> = ["detach-client"].iter().chain(args).copied().collect();
    wire.run(4, &line, Some(pane))
}

#[test]
fn detach_client_s_detaches_every_client_of_the_session_it_names() {
    for session in ["w", "=w", "$0"] {
        let mut wire = viewers();
        assert_eq!(detach(&mut wire, &["-s", session], 1), None);
        assert_eq!(shown_sessions(&wire), [None, None, Some(1)], "{session}");
        wire.assert_detached_from("w", &[1, 2]);
        assert_eq!(wire.shown(3).1, None);
    }
}

#[test]
fn detach_client_s_of_a_session_nobody_shows_detaches_nobody() {
    let mut wire = viewers();
    wire.request(4, new_detached("idle"));
    wire.state.start_queued_panes();
    wire.queued(4);
    assert_eq!(detach(&mut wire, &["-s", "idle"], 0), None);
    let missing = detach(&mut wire, &["-s", "nope"], 0);
    assert_eq!(missing.as_deref(), Some("can't find session: nope"));
    assert_eq!(shown_sessions(&wire), [Some(0), Some(0), Some(1)]);
}

#[test]
fn detach_client_takes_the_client_used_last_in_the_panes_session_then_in_any() {
    let mut wire = viewers();
    for left in [
        [None, Some(0), Some(1)],
        [None, None, Some(1)],
        [None, None, None],
    ] {
        assert_eq!(detach(&mut wire, &[], 0), None);
        assert_eq!(shown_sessions(&wire), left);
    }
    for args in [&[][..], &["-s", "w"]] {
        let none_left = detach(&mut wire, args, 0);
        assert_eq!(none_left.as_deref(), Some("no client attached"), "{args:?}");
    }
    let missing = detach(&mut wire, &["-s", "nope"], 0);
    assert_eq!(missing.as_deref(), Some("can't find session: nope"));
}

#[test]
fn detach_client_s_ends_a_destroy_unattached_session() {
    let mut wire = viewers_of_a_session_that_ends_with_them();
    assert_eq!(detach(&mut wire, &["-s", "w"], 0), None);
    assert!(wire.state.focus_of_pane(PaneId(0)).is_none());
    wire.assert_detached_from("w", &[1, 2]);
}

#[test]
fn a_key_detaches_every_client_of_the_session_it_names() {
    let bound = "[bindings]\nb = \"detach-client -s b\"\nw = \"detach-client -s w\"\n";
    let mut wire = viewers();
    wire.state.apply_config(config_from(bound));
    for (key, left) in [(b"\x02b", [Some(0), Some(0), None]), (b"\x02w", [None; 3])] {
        wire.request(1, ClientMessage::Input(key.to_vec()));
        assert_eq!(shown_sessions(&wire), left);
    }
}

/// The text drawn on client `n` since the last look, empty when nothing changed.
fn drawn(wire: &mut Wire, n: u64) -> String {
    wire.state.render_dirty();
    wire.queued(n)
        .iter()
        .filter_map(|msg| match msg {
            ServerMessage::Frame(update) => Some(&update.runs),
            _ => None,
        })
        .flatten()
        .map(text)
        .collect()
}

#[test]
fn command_lines_act_on_the_client_used_last() {
    for (line, wanted) in [
        (&["display-message", "hello"][..], "hello"),
        (&["display-panes"], ""),
        (&["choose-tree"], "choose-tree"),
    ] {
        let mut wire = viewers();
        wire.request(3, ClientMessage::Input(b"x".to_vec()));
        assert_eq!(wire.run(4, line, Some(0)), None);
        let first = drawn(&mut wire, 1);
        assert!(
            !first.is_empty() && first.contains(wanted),
            "{line:?}: {first:?}"
        );
        assert_eq!(drawn(&mut wire, 2), "", "{line:?}: connected last");
        assert_eq!(drawn(&mut wire, 3), "", "{line:?}: used last, on b");
    }
}

#[test]
fn a_new_client_is_picked_until_it_leaves() {
    let mut wire = viewers();
    wire.attach(5, "w");
    assert_eq!(wire.run(4, &["display-message", "hello"], Some(0)), None);
    assert!(drawn(&mut wire, 5).contains("hello"));
    wire.request(5, ClientMessage::Input(b"\x02d".to_vec()));
    drawn(&mut wire, 1);
    assert_eq!(wire.run(4, &["display-message", "again"], Some(0)), None);
    assert!(drawn(&mut wire, 1).contains("again"));
}

#[test]
fn a_moved_client_is_the_one_used_last_where_it_goes() {
    let mut wire = viewers();
    wire.request(3, ClientMessage::Input(b"x".to_vec()));
    let to_b = ["switch-client", "-t", "b"];
    assert_eq!(wire.run(4, &to_b, Some(0)), None);
    drawn(&mut wire, 1);
    drawn(&mut wire, 3);
    assert_eq!(wire.run(4, &["display-message", "hello"], Some(1)), None);
    assert!(drawn(&mut wire, 1).contains("hello"));
    assert_eq!(drawn(&mut wire, 3), "");
}
