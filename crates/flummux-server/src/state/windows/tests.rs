use flummux_config::InputMode;
use flummux_protocol::{DetachReason, ServerMessage, Size};
use tokio::sync::mpsc;

use super::super::harness::{
    CWD, Command, Harness, P0, P1, P2, P3, Policy, SpawnError, agent, drain, human, new_window,
};
use super::*;
use crate::command::{Axis, CommandKind};
use crate::policy::Denied;
use crate::pty::PaneRequest;

const W0: WindowId = WindowId(0);
const W1: WindowId = WindowId(1);
const W2: WindowId = WindowId(2);
const W3: WindowId = WindowId(3);

fn session_mut(h: &mut Harness) -> &mut Session {
    h.state.sessions.get_mut(&SessionId(0)).unwrap()
}

/// Session `$0` with windows `@0` (index 0, `%0`), `@2` (index 2, `%2`)
/// and `@3` (index 1, `%3`), so index order differs from id order.
/// `@0` is active and there is no last window.
fn gapped() -> (Harness, mpsc::Receiver<ServerMessage>) {
    let (mut h, rx) = with_a_gap();
    let (window, pane) = h.new_window(0, false);
    assert_eq!((window, pane), (WindowId(3), P3));
    assert_eq!(h.window_of(3).index, 1);
    assert_eq!(h.session(0).last_window, None);
    (h, rx)
}

/// Session `$0` with windows at indices 0 and 2: index 1's window
/// closed when its pane exited.
fn with_a_gap() -> (Harness, mpsc::Receiver<ServerMessage>) {
    let (mut h, rx) = Harness::viewing(16);
    h.new_window(0, false);
    h.new_window(0, false);
    h.state.pane_exited(P1);
    (h, rx)
}

#[test]
fn new_window_takes_lowest_free_index_and_becomes_active() {
    let (mut h, _rx) = with_a_gap();
    let (window, pane) = h.new_window(0, true);
    assert_eq!(h.window_of(pane.0).index, 1);
    let session = h.session(0);
    assert_eq!((session.active, session.last_window), (window, Some(W0)));
    assert!(session.dirty);
    let (id, spec, size) = h.last_spawn();
    assert_eq!(id, pane);
    assert_eq!(spec.cwd, Some(CWD.into()));
    assert_eq!(size, Size::new(80, 24));
}

#[test]
fn new_window_without_focus_keeps_the_current_window() {
    let (mut h, _rx) = Harness::viewing(16);
    let (window, pane) = h.new_window(0, false);
    assert_eq!((window, pane), (WindowId(1), P1));
    assert_eq!(h.window_of(1).index, 1);
    let session = h.session(0);
    assert_eq!((session.active, session.last_window), (W0, None));
    assert_eq!(session.windows.len(), 2);
}

#[test]
fn new_window_for_unknown_session_errors() {
    let (mut h, _rx) = Harness::viewing(16);
    assert!(matches!(
        h.run(human(1), new_window(9, true)),
        Err(CommandError::UnknownSession(SessionId(9)))
    ));
    assert_eq!(h.spawned.lock().unwrap().len(), 1);
}

#[test]
fn failed_new_window_adds_nothing() {
    let (mut h, _rx) = Harness::viewing(16);
    let cmd = Command::NewWindow {
        session: SessionId(0),
        command: Some(Vec::new()),
        cwd: Some("/elsewhere".into()),
        focus: true,
    };
    assert!(matches!(
        h.run(human(1), cmd),
        Err(CommandError::Spawn(SpawnError::EmptyCommand))
    ));
    assert_eq!(h.session(0).windows.len(), 1);
    assert_eq!(h.session(0).active, W0);
    assert_eq!(h.new_window(0, false).0, WindowId(1));
}

#[test]
fn new_window_honours_an_explicit_cwd() {
    let (mut h, _rx) = Harness::viewing(16);
    let cmd = Command::NewWindow {
        session: SessionId(0),
        command: None,
        cwd: Some("/elsewhere".into()),
        focus: false,
    };
    h.run(human(1), cmd).unwrap();
    let (_, spec, _) = h.last_spawn();
    assert_eq!(spec.cwd, Some("/elsewhere".into()));
}

#[test]
fn agent_new_window_without_focus_allowed_in_safe_mode() {
    let (mut h, _rx) = Harness::viewing(16);
    let outcome = h.run(agent(7), new_window(0, false));
    assert!(matches!(outcome, Ok(Outcome::WindowCreated { .. })));
    h.assert_agent_owns(7, 1);
}

#[test]
fn exiting_last_pane_of_active_window_selects_last_window() {
    let (mut h, _rx) = Harness::viewing(16);
    h.new_window(0, false);
    h.new_window(0, true);
    assert_eq!(h.session(0).last_window, Some(W0));
    assert_eq!(h.active_after_exit(P2), W0);
    assert_eq!(h.session(0).last_window, None);
    assert_eq!(h.session(0).windows.len(), 2);
    assert!(h.session(0).dirty);
}

#[test]
fn without_a_last_window_the_nearest_lower_index_is_selected() {
    let (mut h, _rx) = gapped();
    let session = session_mut(&mut h);
    session.active = WindowId(2);
    assert_eq!(h.active_after_exit(P2), WindowId(3));
}

#[test]
fn without_a_lower_index_the_nearest_higher_one_is_selected() {
    let (mut h, _rx) = gapped();
    assert_eq!(h.active_after_exit(P0), WindowId(3));
}

#[test]
fn closing_an_inactive_window_keeps_the_active_one() {
    let (mut h, _rx) = Harness::viewing(16);
    let (window, _) = h.new_window(0, true);
    assert_eq!(h.active_after_exit(P0), window);
    assert_eq!(h.session(0).last_window, None);
}

#[test]
fn exiting_last_pane_of_last_window_ends_session() {
    let (mut h, mut rx) = Harness::viewing(16);
    h.new_window(0, true);
    assert!(!h.state.pane_exited(P1));
    assert!(h.state.pane_exited(P0));
    assert_session_ended(&h, &mut rx);
    assert!(!h.state.pane_exited(P0));
}

/// Asserts the session is gone and `rx`'s client was told why.
fn assert_session_ended(h: &Harness, rx: &mut mpsc::Receiver<ServerMessage>) {
    let detached = ServerMessage::Detached {
        reason: DetachReason::SessionExited,
    };
    assert!(drain(rx).contains(&detached));
    assert!(h.state.sessions.is_empty());
}

#[test]
fn select_remembers_the_previous_window_only_when_focus_moves() {
    let (mut h, _rx) = Harness::viewing(16);
    let (window, _) = h.new_window(0, false);
    let session = session_mut(&mut h);
    select(session, W0);
    assert_eq!(session.last_window, None);
    select(session, window);
    assert_eq!((session.active, session.last_window), (window, Some(W0)));
}

/// Selects `target` in session `$0`.
fn select_in_session(target: WindowTarget) -> Command {
    Command::SelectWindow {
        session: SessionId(0),
        target,
    }
}

/// Selecting `target` in session `$0`, which should select `window`.
fn to(target: WindowTarget, window: WindowId) -> (Command, Outcome) {
    (
        select_in_session(target),
        Outcome::WindowSelected { window },
    )
}

#[test]
fn select_window_next_previous_wrap_and_last_toggles() {
    let (mut h, _rx) = Harness::viewing(16);
    h.new_window(0, false);
    h.new_window(0, true);
    session_mut(&mut h).dirty = false;
    h.assert_selects(&[to(WindowTarget::Next, W0)]);
    assert_eq!(h.session(0).last_window, Some(W2));
    assert!(h.session(0).dirty);
    let last = WindowTarget::Last;
    h.assert_selects(&[
        to(WindowTarget::Previous, W2),
        to(last, W0),
        to(last, W2),
        to(WindowTarget::Previous, W1),
        to(WindowTarget::Next, W2),
        to(WindowTarget::Index(0), W0),
    ]);
    assert_eq!(h.session(0).last_window, Some(W2));
}

#[test]
fn select_window_steps_by_index_not_id() {
    let (mut h, _rx) = gapped();
    let (next, previous) = (WindowTarget::Next, WindowTarget::Previous);
    let steps = [
        (next, W3),
        (next, W2),
        (next, W0),
        (previous, W2),
        (previous, W3),
    ];
    h.assert_selects(&steps.map(|(target, window)| to(target, window)));
    h.assert_selects(&[to(WindowTarget::Index(2), W2)]);
}

#[test]
fn select_window_missing_index_and_no_last_error() {
    let (mut h, _rx) = Harness::viewing(16);
    h.new_window(0, false);
    let mut error = |cmd: Command| h.run(human(1), cmd).unwrap_err().to_string();
    let missing = select_in_session(WindowTarget::Index(7));
    assert_eq!(error(missing), "can't find window: 7");
    assert_eq!(
        error(select_in_session(WindowTarget::Last)),
        "no last window"
    );
    let unknown = Command::SelectWindow {
        session: SessionId(9),
        target: WindowTarget::Next,
    };
    assert_eq!(error(unknown), "can't find session: $9");
    let session = h.session(0);
    assert_eq!((session.active, session.last_window), (W0, None));
}

#[test]
fn selecting_the_active_window_changes_nothing() {
    let (mut h, _rx) = Harness::viewing(16);
    h.assert_selects(&[to(WindowTarget::Next, W0), to(WindowTarget::Previous, W0)]);
    h.new_window(0, true);
    session_mut(&mut h).dirty = false;
    h.assert_selects(&[to(WindowTarget::Index(1), W1)]);
    let session = h.session(0);
    assert_eq!(session.last_window, Some(W0));
    assert!(!session.dirty);
}

fn indices(h: &Harness) -> Vec<(WindowId, u32)> {
    let mut windows: Vec<_> = h
        .session(0)
        .windows
        .values()
        .map(|w| (w.id, w.index))
        .collect();
    windows.sort_by_key(|&(_, index)| index);
    windows
}

/// Session `$0` with windows `@0`, `@1` and `@2` numbered from 1 under `edit`.
fn three_from_one(edit: impl FnOnce(&mut flummux_config::Options)) -> Harness {
    let mut h = Harness::with_options(|o| {
        o.base_index = 1;
        edit(o);
    });
    h.create(None);
    h.new_window(0, false);
    h.new_window(0, false);
    h
}

#[test]
fn base_index_starts_numbering() {
    let mut h = Harness::with_options(|o| o.base_index = 1);
    h.create(None);
    assert_eq!(h.window_of(0).index, 1);
    h.new_window(0, false);
    assert_eq!(h.window_of(1).index, 2);
}

#[test]
fn renumber_windows_closes_gaps() {
    let mut h = three_from_one(|o| o.renumber_windows = true);
    h.state.pane_exited(P1);
    assert_eq!(indices(&h), [(W0, 1), (WindowId(2), 2)]);
    assert_eq!(h.session(0).active, W0);
}

#[test]
fn without_renumber_windows_gaps_stay() {
    let mut h = three_from_one(|_| ());
    h.state.pane_exited(P1);
    assert_eq!(indices(&h), [(W0, 1), (WindowId(2), 3)]);
}

#[test]
fn renumbering_keeps_the_last_window() {
    let mut h = three_from_one(|o| o.renumber_windows = true);
    h.run(human(0), select_in_session(WindowTarget::Index(3)))
        .unwrap();
    h.run(human(0), select_in_session(WindowTarget::Index(2)))
        .unwrap();
    h.state.pane_exited(P0);
    assert_eq!(indices(&h), [(W1, 1), (WindowId(2), 2)]);
    assert_eq!(h.session(0).last_window, Some(WindowId(2)));
    h.run(human(0), select_in_session(WindowTarget::Last))
        .unwrap();
    assert_eq!(h.session(0).active, WindowId(2));
}

#[test]
fn indices_at_the_top_of_the_range_do_not_overflow() {
    let mut h = Harness::with_options(|o| o.renumber_windows = true);
    h.state.config.windows.base_index = u32::MAX - 1;
    h.create(None);
    h.new_window(0, false);
    h.new_window(0, false);
    h.state.pane_exited(P0);
    assert_eq!(h.session(0).windows.len(), 2);
}

fn kill(pane: u32) -> Command {
    Command::KillPane { pane: PaneId(pane) }
}

fn break_pane(pane: u32, focus: bool) -> Command {
    Command::BreakPane {
        pane: PaneId(pane),
        focus,
    }
}

#[test]
fn kill_last_pane_closes_window() {
    let (mut h, _rx) = Harness::viewing(16);
    let (window, pane) = h.new_window(0, true);
    assert_eq!(pane, P1);
    assert!(matches!(h.run(human(1), kill(1)), Ok(Outcome::PaneKilled)));
    assert!(!h.session(0).windows.contains_key(&window));
    assert_eq!(h.session(0).active, W0);
}

#[test]
fn kill_last_pane_of_session_ends_it() {
    let (mut h, mut rx) = Harness::viewing(16);
    h.run(human(1), kill(0)).unwrap();
    assert_session_ended(&h, &mut rx);
}

/// Two split panes in window `@0`, with `%1` broken out as a human.
fn broken_second_pane(focus: bool) -> (Harness, mpsc::Receiver<ServerMessage>) {
    let (mut h, rx) = Harness::viewing_split(&[(0, Axis::LeftRight, true)]);
    let outcome = h.run(human(1), break_pane(1, focus));
    assert!(matches!(outcome, Ok(Outcome::PaneBroken { window: W1 })));
    (h, rx)
}

#[test]
fn break_pane_moves_it_to_new_window_and_focuses() {
    let (h, _rx) = broken_second_pane(true);
    let session = h.session(0);
    assert_eq!((session.active, session.last_window), (W1, Some(W0)));
    assert_eq!(session.windows[&W1].index, 1);
    assert_eq!(h.window_of(1).layout.panes(), [P1]);
    assert_eq!(h.window_of(0).layout.panes(), [P0]);
    assert_eq!(h.focus_of(0), (P0, None));
    assert_eq!(h.pane(1).size, Size::new(80, 24));
    assert_eq!(
        h.requests(0).last(),
        Some(&PaneRequest::Resize(Size::new(80, 24)))
    );
    assert_eq!(h.requests(1), [PaneRequest::Resize(Size::new(80, 24))]);
}

#[test]
fn break_pane_missing_from_its_layout_changes_nothing() {
    let (mut h, _rx) =
        Harness::viewing_split(&[(0, Axis::LeftRight, false), (0, Axis::TopBottom, false)]);
    h.window_of_mut(1).layout.remove(P1);
    let windows = h.session(0).windows.len();
    assert!(matches!(
        h.run(human(1), break_pane(1, true)),
        Err(CommandError::PaneNotFound(P1))
    ));
    assert!(h.session(0).windows[&W0].panes.contains_key(&P1));
    assert_eq!(h.session(0).windows.len(), windows);
}

#[test]
fn break_pane_d_keeps_focus() {
    let (h, _rx) = broken_second_pane(false);
    let session = h.session(0);
    assert_eq!((session.active, session.last_window), (W0, None));
    assert_eq!(h.window_of(1).layout.panes(), [P1]);
}

#[test]
fn break_only_pane_is_an_error() {
    let (mut h, _rx) = Harness::viewing(16);
    let err = h.run(human(1), break_pane(0, true)).unwrap_err();
    assert_eq!(err.to_string(), "can't break with only one pane");
    assert_eq!(h.session(0).windows.len(), 1);
    assert!(matches!(
        h.run(human(1), break_pane(9, true)),
        Err(CommandError::PaneNotFound(PaneId(9)))
    ));
}

#[test]
fn agent_break_pane_d_allowed() {
    let (mut h, _rx) = split_for_agent();
    let outcome = h.run(agent(7), break_pane(1, false));
    assert!(matches!(outcome, Ok(Outcome::PaneBroken { .. })));
}

fn split_for_agent() -> (Harness, mpsc::Receiver<ServerMessage>) {
    Harness::viewing_split(&[(0, Axis::LeftRight, false)])
}

#[test]
fn agent_break_pane_focusing_needs_select_window() {
    let (mut h, _rx) = split_for_agent();
    let denied = h.run(agent(7), break_pane(1, true));
    assert!(matches!(
        denied,
        Err(CommandError::Denied(Denied {
            kind: CommandKind::SelectWindow,
            ..
        }))
    ));
    assert_eq!(h.window_of(0).layout.panes(), [P0, P1]);
    h.state.config.policy =
        Policy::with_dangerous([CommandKind::SelectWindow], InputMode::OwnPanes);
    assert!(h.run(agent(7), break_pane(1, true)).is_ok());
    assert_eq!(h.session(0).active, W1);
}
