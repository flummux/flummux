use flummux_protocol::{ServerMessage, Size};

use super::super::harness::{
    CWD, Command, Harness, P0, P1, P2, P3, Policy, SpawnError, agent, drain, human, new_window,
    split, type_into,
};
use super::*;
use crate::bindings::SendKey;
use crate::command::Requester;

#[test]
fn send_input_writes_to_pane() {
    let mut h = Harness::with_session();
    assert!(matches!(
        h.run(human(0), type_into(0)),
        Ok(Outcome::InputSent)
    ));
    assert_eq!(h.requests(0), [PaneRequest::Write(b"x".to_vec())]);
    assert!(matches!(
        h.run(human(0), type_into(5)),
        Err(CommandError::PaneNotFound(PaneId(5)))
    ));
}

#[test]
fn full_pane_queue_is_pane_busy_not_a_panic() {
    let mut h = Harness::new(Policy::safe(), 1);
    h.create(None);
    h.run(human(0), type_into(0)).unwrap();
    assert!(matches!(
        h.run(human(0), type_into(0)),
        Err(CommandError::PaneBusy(PaneId(0)))
    ));
    h.receivers.lock().unwrap().clear();
    assert!(matches!(
        h.run(human(0), type_into(0)),
        Err(CommandError::PaneNotFound(PaneId(0)))
    ));
}

#[test]
fn split_spawns_new_pane_at_its_rect_and_resizes_the_original() {
    let (mut h, _rx) = Harness::viewing(16);
    let outcome = h.run(human(1), split(0, Axis::LeftRight, true));
    assert!(matches!(outcome, Ok(Outcome::PaneCreated { pane: P1 })));
    let (id, spec, size) = h.last_spawn();
    assert_eq!(id, P1);
    assert_eq!(spec.argv, ["/bin/sh"]);
    assert_eq!(spec.cwd, Some(CWD.into()));
    assert_eq!(size, Size::new(39, 24));
    assert_eq!(h.requests(0), [PaneRequest::Resize(Size::new(40, 24))]);
    assert_eq!(h.requests(1), [] as [PaneRequest; 0]);
    assert_eq!(h.pane(1).size, Size::new(39, 24));
    assert_eq!(h.window_of(0).layout.panes(), [P0, P1]);
    assert_eq!(h.focus_of(0), (P1, Some(P0)));
    assert!(h.session(0).dirty);
}

#[test]
fn split_without_focus_keeps_the_active_pane_and_honours_cwd() {
    let (mut h, _rx) = Harness::viewing(16);
    let cmd = Command::SplitPane {
        pane: P0,
        axis: Axis::TopBottom,
        command: Some(vec!["top".to_owned()]),
        cwd: Some("/elsewhere".into()),
        focus: false,
    };
    h.run(human(1), cmd).unwrap();
    let (_, spec, size) = h.last_spawn();
    assert_eq!(spec.argv, ["top"]);
    assert_eq!(spec.cwd, Some("/elsewhere".into()));
    assert_eq!(size, Size::new(80, 11));
    assert_eq!(h.focus_of(0), (P0, None));
}

#[test]
fn split_unzooms_the_window() {
    let (mut h, _rx) = Harness::viewing(16);
    h.window_of_mut(0).zoomed = true;
    h.split(0, Axis::LeftRight, false);
    assert!(!h.window_of(0).zoomed);
    assert_eq!(h.requests(0), [PaneRequest::Resize(Size::new(40, 24))]);
}

#[test]
fn split_too_small_spawns_nothing() {
    let (mut h, _rx) = Harness::viewing_sized(16, Size::new(2, 24));
    assert!(matches!(
        h.run(human(1), split(0, Axis::LeftRight, true)),
        Err(CommandError::PaneTooSmall(P0))
    ));
    assert_eq!(h.spawned.lock().unwrap().len(), 1);
    assert!(matches!(
        h.run(human(1), split(9, Axis::LeftRight, true)),
        Err(CommandError::PaneNotFound(PaneId(9)))
    ));
}

#[test]
fn failed_spawn_leaves_layout_unchanged() {
    let (mut h, _rx) = Harness::viewing(16);
    h.window_of_mut(0).zoomed = true;
    let cmd = Command::SplitPane {
        pane: P0,
        axis: Axis::LeftRight,
        command: Some(Vec::new()),
        cwd: None,
        focus: true,
    };
    assert!(matches!(
        h.run(human(1), cmd),
        Err(CommandError::Spawn(SpawnError::EmptyCommand))
    ));
    let window = h.window_of(0);
    assert_eq!(window.layout.panes(), [P0]);
    assert_eq!((window.active, window.zoomed), (P0, true));
    assert_eq!(h.requests(0), [] as [PaneRequest; 0]);
    assert_eq!(h.split(0, Axis::LeftRight, false), P1);
}

#[test]
fn agent_split_pane_is_owned_by_the_agent() {
    let (mut h, _rx) = Harness::viewing(16);
    let outcome = h.run(agent(7), split(0, Axis::LeftRight, false));
    assert!(matches!(outcome, Ok(Outcome::PaneCreated { pane: P1 })));
    h.assert_agent_owns(7, 1);
}

#[test]
fn agent_focus_moves_need_dangerous() {
    let (mut h, _rx) = Harness::viewing(16);
    let (pane, window) = (split(0, Axis::LeftRight, true), new_window(0, true));
    h.assert_agent_focus_moves_need_allow(pane, window);
}

#[test]
fn exiting_pane_gives_space_to_sibling_and_focus_to_last_active() {
    let (mut h, _rx) =
        Harness::viewing_split(&[(0, Axis::LeftRight, true), (1, Axis::TopBottom, true)]);
    set_active(h.window_of_mut(0), P0);
    assert_eq!(h.window_of(0).last_active, Some(P2));
    for pane in 0..3 {
        h.requests(pane);
    }
    h.window_of_mut(0).zoomed = true;
    assert!(!h.state.pane_exited(P0));
    let window = h.window_of(1);
    let rects: Vec<_> = window
        .layout
        .rects()
        .into_iter()
        .map(|(id, r)| (id, r.col, r.cols))
        .collect();
    assert_eq!(rects, [(P1, 0, 80), (P2, 0, 80)]);
    assert_eq!(window.active, P2);
    assert!(!window.zoomed);
    assert!(!window.panes.contains_key(&P0));
    assert_eq!(h.requests(1), [PaneRequest::Resize(Size::new(80, 12))]);
    assert_eq!(h.requests(2), [PaneRequest::Resize(Size::new(80, 11))]);
    assert!(h.session(0).dirty);
}

#[test]
fn exiting_active_pane_without_last_active_focuses_the_next_in_tree_order() {
    let (mut h, _rx) =
        Harness::viewing_split(&[(0, Axis::LeftRight, false), (0, Axis::LeftRight, false)]);
    assert_eq!(h.window_of(0).layout.panes(), [P0, P2, P1]);
    assert!(!h.state.pane_exited(P0));
    assert_eq!(h.focus_of(1), (P2, None));
}

#[test]
fn exiting_active_pane_with_dead_last_active_focuses_the_previous_in_tree_order() {
    let (mut h, _rx) = Harness::viewing_split(&[
        (0, Axis::LeftRight, true),
        (0, Axis::LeftRight, false),
        (1, Axis::LeftRight, false),
    ]);
    assert_eq!(h.window_of(0).layout.panes(), [P0, P2, P1, P3]);
    h.state.pane_exited(P0);
    assert_eq!(h.focus_of(1), (P1, None));
    h.state.pane_exited(P1);
    assert_eq!(h.window_of(2).active, P2);
}

#[test]
fn output_from_an_exited_pane_is_ignored() {
    let (mut h, mut rx) = Harness::viewing(16);
    h.split(0, Axis::LeftRight, false);
    h.state.pane_exited(P1);
    h.state.render_dirty();
    drain(&mut rx);
    h.state.pane_output(P1, b"x");
    assert!(!h.session(0).dirty);
    h.state.render_dirty();
    assert_eq!(drain(&mut rx), [] as [ServerMessage; 0]);
}

#[test]
fn output_from_inactive_window_does_not_redraw() {
    let (mut h, mut rx) = Harness::viewing(16);
    h.new_window(0, true);
    h.state.render_dirty();
    drain(&mut rx);
    h.state.pane_output(P0, b"x");
    h.state.render_dirty();
    assert_eq!(drain(&mut rx), [] as [ServerMessage; 0]);
    h.state.pane_output(P1, b"x");
    h.state.render_dirty();
    assert!(matches!(drain(&mut rx)[..], [ServerMessage::Frame(_)]));
}

#[test]
fn client_smaller_than_layout_minimum_is_clipped_not_panicking() {
    let (mut h, mut rx) = Harness::viewing_sized(16, Size::new(7, 1));
    h.splits(&[
        (0, Axis::LeftRight, false),
        (0, Axis::LeftRight, false),
        (1, Axis::LeftRight, false),
    ]);
    let one = Size::new(1, 1);
    for pane in 0..4 {
        assert_eq!(h.pane(pane).size, one);
    }
    assert!(matches!(
        h.run(human(1), split(0, Axis::LeftRight, false)),
        Err(CommandError::PaneTooSmall(P0))
    ));
    h.resize(1, Size::new(2, 1)).unwrap();
    assert_eq!(h.window_of(0).layout.size(), Size::new(7, 1));
    for pane in 0..4 {
        assert_eq!(h.pane(pane).size, one);
    }
    h.state.render_dirty();
    let frames = drain(&mut rx);
    let Some(ServerMessage::Frame(last)) = frames.last() else {
        panic!("no frame after the resize: {frames:?}");
    };
    assert_eq!(last.size, Size::new(2, 1));
}

#[test]
fn send_keys_by_agent_follows_input_policy() {
    use crate::bindings::send_keys_command;
    let keys = [SendKey::Text("ls".into())];
    let typing = |h: &Harness, pane: u32| {
        let modes = h.state.pane_modes(PaneId(pane)).unwrap();
        send_keys_command(PaneId(pane), &keys, modes).unwrap()
    };

    let mut h = Harness::with_session();
    let cmd = typing(&h, 0);
    assert!(matches!(
        h.run(agent(1), cmd.clone()),
        Err(CommandError::Denied(_))
    ));
    assert_eq!(h.requests(0), [] as [PaneRequest; 0]);
    assert!(matches!(h.run(human(0), cmd), Ok(Outcome::InputSent)));

    let (mut h, _rx) = Harness::viewing(16);
    h.run(agent(1), split(0, Axis::LeftRight, false)).unwrap();
    let own = typing(&h, 1);
    assert!(matches!(h.run(agent(1), own), Ok(Outcome::InputSent)));
    assert_eq!(h.requests(1), [PaneRequest::Write(b"ls".to_vec())]);

    let agents = flummux_config::Agents {
        input: flummux_config::InputMode::Any,
        ..flummux_config::Agents::default()
    };
    let mut h = Harness::new(Policy::from_config(&agents).unwrap(), 16);
    h.create(None);
    let cmd = typing(&h, 0);
    assert!(matches!(h.run(agent(1), cmd), Ok(Outcome::InputSent)));
    assert_eq!(h.requests(0), [PaneRequest::Write(b"ls".to_vec())]);
}

fn kill(pane: u32) -> Command {
    Command::KillPane { pane: PaneId(pane) }
}

#[test]
fn kill_pane_removes_it_and_relayouts() {
    let (mut h, _rx) = Harness::viewing_split(&[(0, Axis::LeftRight, true)]);
    assert_eq!(h.requests(0), [PaneRequest::Resize(Size::new(40, 24))]);
    assert!(matches!(h.run(human(1), kill(1)), Ok(Outcome::PaneKilled)));
    let window = h.window_of(0);
    assert_eq!(window.layout.panes(), [P0]);
    assert!(!window.panes.contains_key(&P1));
    assert_eq!(h.focus_of(0), (P0, None));
    assert_eq!(h.requests(0), [PaneRequest::Resize(Size::new(80, 24))]);
    assert!(matches!(
        h.run(human(1), kill(1)),
        Err(CommandError::PaneNotFound(P1))
    ));
}

#[test]
fn agent_if_pane_command_checked_as_its_branch() {
    use crate::bindings::{Binding, PanePattern, command_for};
    use crate::command::CommandKind;
    use crate::model::ClientId;

    let (mut h, _rx) = Harness::viewing(16);
    let binding = Binding::IfPaneCommand {
        pattern: PanePattern::new("^nvim$").unwrap(),
        then: Box::new(Binding::KillPane),
        otherwise: Some(Box::new(Binding::ZoomPane)),
    };
    let focus = h.state.focus(ClientId(1)).unwrap();
    let run_as_agent = |h: &mut Harness, process: &str| {
        *h.foreground.lock().unwrap() = Some(process.to_owned());
        let branch = h.state.resolve_binding(&binding, focus).unwrap();
        let command = command_for(branch, Requester::Attached(ClientId(1)), focus).unwrap();
        h.run(agent(7), command)
    };
    let denied = run_as_agent(&mut h, "nvim");
    assert!(
        matches!(&denied, Err(CommandError::Denied(d)) if d.kind == CommandKind::KillPane),
        "{denied:?}"
    );
    let allowed = run_as_agent(&mut h, "zsh");
    assert!(allowed.is_ok(), "{allowed:?}");
}

/// `%0` has printed enough lines to have history, and `h.take_dirty(0)` is
/// clear.
fn with_history() -> Harness {
    let mut h = Harness::with_session();
    h.print_lines(0, 60);
    h.take_dirty(0);
    h
}

fn scroll(pane: u32, lines: i32) -> Command {
    Command::ScrollPane {
        pane: PaneId(pane),
        lines,
    }
}

#[test]
fn scroll_pane_moves_the_view_and_redraws() {
    let mut h = with_history();
    assert_eq!(
        h.run(human(0), scroll(0, 5)).ok(),
        Some(Outcome::PaneScrolled)
    );
    assert_eq!(h.pane(0).screen.scroll_position().0, 5);
    assert!(h.take_dirty(0));
    h.run(human(0), scroll(0, -5)).unwrap();
    assert_eq!(h.pane(0).screen.scroll_position().0, 0);
    h.take_dirty(0);
    h.run(human(0), scroll(0, -5)).unwrap();
    assert!(!h.take_dirty(0), "a view that did not move needs no redraw");
    assert!(matches!(
        h.run(human(0), scroll(9, 1)),
        Err(CommandError::PaneNotFound(PaneId(9)))
    ));
}

#[test]
fn typing_into_scrolled_pane_returns_to_bottom() {
    let mut h = with_history();
    h.run(human(0), scroll(0, 5)).unwrap();
    h.take_dirty(0);
    h.run(human(0), type_into(0)).unwrap();
    assert_eq!(h.pane(0).screen.scroll_position().0, 0);
    assert!(h.take_dirty(0));
}

#[test]
fn input_that_fails_leaves_the_view_where_it_was() {
    let mut h = Harness::new(Policy::safe(), 1);
    h.create(None);
    h.print_lines(0, 60);
    h.run(human(0), type_into(0)).unwrap();
    h.run(human(0), scroll(0, 5)).unwrap();
    assert!(matches!(
        h.run(human(0), type_into(0)),
        Err(CommandError::PaneBusy(_))
    ));
    assert_eq!(h.pane(0).screen.scroll_position().0, 5);
}
