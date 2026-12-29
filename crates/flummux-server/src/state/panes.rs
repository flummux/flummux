//! Typing into panes, splitting them, and closing them when they exit.

use super::spawn::Launch;
use super::{State, leave_focus, move_focus};
use crate::command::{Actor, Axis, CommandError, Outcome};
use crate::layout::{LayoutError, Removal};
use crate::model::{ClientId, Pane, PaneId, Window};
use crate::pty::input::Refused;

impl State {
    pub(super) fn send_input(&mut self, pane: PaneId, bytes: Vec<u8>) -> Result<(), CommandError> {
        let target = self
            .pane_mut(pane)
            .ok_or(CommandError::PaneNotFound(pane))?;
        match target.handle.input.write(bytes) {
            Ok(()) => Ok(()),
            Err(Refused::Full) => Err(CommandError::PaneBusy(pane)),
            Err(Refused::Gone) => Err(CommandError::TerminalClosed(pane)),
        }
    }

    /// Types `bytes` into `pane` as `actor`: when `typed`, as a person types,
    /// which returns a scrolled pane to live output, and as an agent, which
    /// pulses the pane's border. Returns the pane's output cursor once the
    /// bytes are queued, where `actor` may read the pane (see
    /// [`State::hand_cursor`]).
    pub(super) fn type_input(
        &mut self,
        actor: &Actor,
        pane: PaneId,
        bytes: Vec<u8>,
        typed: bool,
    ) -> Result<Option<u64>, CommandError> {
        self.send_input(pane, bytes)?;
        if typed {
            self.return_to_live(pane);
        }
        if matches!(actor, Actor::Agent { .. }) {
            self.restart_pulse(pane);
        }
        self.hand_cursor(actor, pane)
    }

    /// How many bytes of typed input a pane's backlog holds: a write larger
    /// than this is refused even by an empty backlog.
    pub(crate) fn input_backlog(&self) -> usize {
        self.limits.input_backlog
    }

    /// Shows `err`, which something done for the person at `client` ran into
    /// (a bound command that failed, typing a busy pane refused, a mouse
    /// copy, the line of `new -P`), as a message if the client is still
    /// attached, as [`State::display_message`] shows one.
    pub(crate) fn show_failed_key(&mut self, client: ClientId, err: &CommandError) {
        if self.focus(client).is_none() {
            return;
        }
        if let Err(shown) = self.display_message(client, err.to_string()) {
            tracing::debug!(%shown, "error not shown to the client");
        }
    }

    /// Returns `pane`, which someone just typed into, to live output.
    pub(super) fn return_to_live(&mut self, pane: PaneId) {
        let Ok((session, target)) = self.pane_in_session_mut(pane) else {
            return;
        };
        if target.screen.scroll_position().0 > 0 {
            target.screen.reset_scroll();
            self.mark_dirty(session);
        }
    }

    pub(super) fn scroll_pane(
        &mut self,
        pane: PaneId,
        lines: i32,
    ) -> Result<Outcome, CommandError> {
        if self.scroll_copy_view(pane, lines) {
            return Ok(Outcome::PaneScrolled);
        }
        let (session, target) = self.pane_in_session_mut(pane)?;
        let before = target.screen.scroll_position();
        target.screen.scroll(lines);
        if target.screen.scroll_position() != before {
            self.mark_dirty(session);
        }
        Ok(Outcome::PaneScrolled)
    }

    pub(super) fn split_pane(
        &mut self,
        actor: &Actor,
        pane: PaneId,
        axis: Axis,
        launch: Launch,
        focus: bool,
    ) -> Result<Outcome, CommandError> {
        let loc = self.locate(pane).ok_or(CommandError::PaneNotFound(pane))?;
        let new = self.next_pane_id();
        let window = self.window(loc).ok_or(CommandError::PaneNotFound(pane))?;
        let mut layout = window.layout.clone();
        layout.split(pane, new, axis).map_err(layout_error)?;
        let rect = layout.rect_of(new).ok_or(CommandError::PaneNotFound(new))?;
        let spawned = self.spawn_in(actor, loc.session, launch, rect.size())?;
        let window = self
            .window_mut(loc)
            .ok_or(CommandError::PaneNotFound(pane))?;
        window.zoomed = false;
        window.layout = layout;
        window.panes.insert(new, spawned);
        if focus {
            set_active(window, new);
        }
        self.mark_dirty(loc.session);
        Ok(Outcome::PaneCreated { pane: new })
    }

    /// Closes `pane` after its process exited: its sibling takes its space
    /// and its window or session closes with it if it was the last. Returns
    /// whether its session ended.
    pub(crate) fn pane_exited(&mut self, pane: PaneId) -> bool {
        let Some(loc) = self.locate(pane) else {
            tracing::debug!(%pane, "exit of an unknown pane ignored");
            return false;
        };
        let Some(window) = self.window_mut(loc) else {
            tracing::warn!(%pane, "exited pane's window is missing");
            return false;
        };
        match withdraw(window, pane).0 {
            Removal::Last => return self.remove_window(loc),
            Removal::NotFound => {
                tracing::warn!(%pane, "exited pane was not in its window's layout");
            }
            Removal::Removed => {}
        }
        self.mark_dirty(loc.session);
        false
    }

    pub(super) fn kill_pane(&mut self, pane: PaneId) -> Result<Outcome, CommandError> {
        if self.locate(pane).is_none() {
            return Err(CommandError::PaneNotFound(pane));
        }
        self.pane_exited(pane);
        Ok(Outcome::PaneKilled)
    }
}

/// Takes `pane` out of `window` unless it is the window's only pane: its
/// sibling takes its space and focus moves off it. Returns how the layout
/// changed and the pane itself.
pub(super) fn withdraw(window: &mut Window, pane: PaneId) -> (Removal, Option<Pane>) {
    let order = window.layout.panes();
    let removal = window.layout.remove(pane);
    if removal == Removal::Last {
        return (removal, None);
    }
    let taken = window.panes.remove(&pane);
    window.zoomed = false;
    refocus(window, pane, &order);
    (removal, taken)
}

/// The error a refused layout change is reported as.
pub(super) fn layout_error(err: LayoutError) -> CommandError {
    match err {
        LayoutError::TooSmall(id) => CommandError::PaneTooSmall(id),
        LayoutError::PaneNotFound(id) => CommandError::PaneNotFound(id),
    }
}

/// Gives `pane` focus in `window`, remembering the pane it moved from.
pub(super) fn set_active(window: &mut Window, pane: PaneId) {
    move_focus(&mut window.active, &mut window.last_panes, pane);
}

/// Moves focus off `dead`, which was at its place in `order` (the
/// window's panes in tree order before it was removed): to the pane active
/// most recently that is still in the window, otherwise the pane before it,
/// otherwise the pane after it.
fn refocus(window: &mut Window, dead: PaneId, order: &[PaneId]) {
    let at = order.iter().position(|id| *id == dead);
    let before = at.and_then(|i| i.checked_sub(1)).and_then(|i| order.get(i));
    let after = at.and_then(|i| order.get(i + 1));
    let nearest = before.or(after).copied();
    leave_focus(&mut window.active, &mut window.last_panes, dead, nearest);
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use crate::outbox::OutboxReceiver;
    use flummux_config::InputMode;
    use flummux_protocol::{ServerMessage, Size};

    use super::super::harness::{
        CWD, Command, Harness, INPUT_BACKLOG, P0, P1, P2, P3, PaneRequest, Policy, SpawnError,
        agent, denied_kind, denying_pane_read, drain, human, new_window, split, type_bytes,
        type_into,
    };
    use super::*;
    use crate::bindings::{Binding, PanePattern, SendKey, send_keys_command};
    use crate::command::{CommandKind, Direction, PaneTarget, Requester};
    use crate::model::ClientId;
    use crate::start_dir::StartDir;

    #[test]
    fn send_input_writes_to_pane() {
        let mut h = Harness::with_session();
        assert!(matches!(
            h.run(human(0), type_into(0)),
            Ok(Outcome::InputSent { .. })
        ));
        assert_eq!(h.requests(0), [PaneRequest::Write(b"x".to_vec())]);
        assert!(matches!(
            h.run(human(0), type_into(5)),
            Err(CommandError::PaneNotFound(PaneId(5)))
        ));
    }

    /// A harness whose agents may type into any pane, with one session.
    fn typing_anywhere() -> Harness {
        let agents = flummux_config::Agents {
            input: InputMode::Any,
            ..flummux_config::Agents::default()
        };
        let mut h = Harness::new(Policy::from_config(&agents).unwrap(), INPUT_BACKLOG);
        h.create(None);
        h
    }

    #[test]
    fn typing_returns_the_cursor_where_the_typist_may_read() {
        let mut h = typing_anywhere();
        h.state.pane_output(P0, b"prompt$ ");
        assert_eq!(
            h.run(human(0), type_bytes(b"a")).ok(),
            Some(Outcome::InputSent { output_at: Some(8) })
        );
        assert!(!h.pane(0).output.is_kept());
        assert_eq!(
            h.run(agent(1), type_bytes(b"b")).ok(),
            Some(Outcome::InputSent { output_at: None })
        );
        assert!(!h.pane(0).output.is_kept());
        assert_eq!(h.typed(0), [b"a".to_vec(), b"b".to_vec()]);
        h.state.config.policy = Policy::from_config(&flummux_config::Agents {
            input: InputMode::Any,
            allow: vec!["pane.read".into()],
            ..flummux_config::Agents::default()
        })
        .unwrap();
        assert_eq!(
            h.run(agent(1), type_bytes(b"c")).ok(),
            Some(Outcome::InputSent { output_at: Some(8) })
        );
        assert!(h.pane(0).output.is_kept());
    }

    #[test]
    fn an_agent_denied_reading_its_own_pane_types_without_a_cursor() {
        let mut h = Harness::with_session();
        assert_eq!(h.agent_split(1, 0), P1);
        h.state.config.policy = denying_pane_read();
        assert_eq!(
            h.run(agent(1), type_into(1)).ok(),
            Some(Outcome::InputSent { output_at: None })
        );
        h.assert_typed_unkept(1, b"x");
    }

    #[test]
    fn input_queued_behind_a_stalled_pane_is_all_delivered_in_order() {
        // The issue's regression test: one more write than the old 256-request
        // queue held.
        let mut h = Harness::with_session();
        let chunks: Vec<Vec<u8>> = (0..257)
            .map(|i| format!("{i:04}").repeat(1024).into_bytes())
            .collect();
        for chunk in &chunks {
            assert!(matches!(
                h.run(human(0), type_bytes(chunk)),
                Ok(Outcome::InputSent { .. })
            ));
        }
        assert_eq!(h.typed(0), chunks);
    }

    #[test]
    fn input_past_the_backlog_bound_is_refused_and_leaves_it_intact() {
        let mut h = Harness::new(Policy::safe(), 2);
        h.create(None);
        assert!(matches!(
            h.run(human(0), type_bytes(b"ab")),
            Ok(Outcome::InputSent { .. })
        ));
        assert!(matches!(
            h.run(human(0), type_bytes(b"c")),
            Err(CommandError::PaneBusy(P0))
        ));
        assert_eq!(h.typed(0), [b"ab"]);
        assert!(matches!(
            h.run(human(0), type_bytes(b"cd")),
            Ok(Outcome::InputSent { .. })
        ));
        h.receivers.lock().unwrap().clear();
        assert!(matches!(
            h.run(human(0), type_bytes(b"e")),
            Err(CommandError::TerminalClosed(P0))
        ));
    }

    #[test]
    fn a_pane_that_exits_with_a_backlog_lets_it_go() {
        let mut h = Harness::with_session();
        h.run(human(0), type_bytes(b"ab")).unwrap();
        h.run(human(0), type_bytes(b"cd")).unwrap();
        h.assert_exit_frees_queued_writes();
    }

    #[test]
    fn split_spawns_new_pane_at_its_rect_and_resizes_the_original() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let outcome = h.run(human(1), split(0, Axis::LeftRight, true));
        assert!(matches!(outcome, Ok(Outcome::PaneCreated { pane: P1 })));
        let (id, spec, size) = h.last_spawn();
        assert_eq!(id, P1);
        assert_eq!(spec.argv, ["/bin/sh"]);
        assert_eq!(spec.cwd, StartDir::Remembered(Some(CWD.into())));
        assert_eq!(size, Size::new(39, 24));
        h.settle();
        assert_eq!(h.requests(0), [PaneRequest::Resize(Size::new(40, 24))]);
        assert_eq!(h.requests(1), [] as [PaneRequest; 0]);
        assert_eq!(h.pane(1).size, Size::new(39, 24));
        assert_eq!(h.window_of(0).layout.panes(), [P0, P1]);
        assert_eq!(h.focus_of(0), (P1, Some(P0)));
        assert!(h.session(0).dirty);
    }

    #[test]
    fn split_without_focus_keeps_the_active_pane_and_honours_cwd() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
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
        assert_eq!(spec.cwd, StartDir::Named("/elsewhere".into()));
        assert_eq!(size, Size::new(80, 11));
        assert_eq!(h.focus_of(0), (P0, None));
    }

    #[test]
    fn split_unzooms_the_window() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.window_of_mut(0).zoomed = true;
        h.assert_split_resizes_p0_after(Harness::settle);
        assert!(!h.window_of(0).zoomed);
    }

    #[test]
    fn split_too_small_spawns_nothing() {
        let (mut h, _rx) = Harness::viewing_sized(INPUT_BACKLOG, Size::new(2, 24));
        h.assert_too_small_to_split();
        assert_eq!(h.spawned.lock().unwrap().len(), 1);
        assert!(matches!(
            h.run(human(1), split(9, Axis::LeftRight, true)),
            Err(CommandError::PaneNotFound(PaneId(9)))
        ));
    }

    #[test]
    fn failed_spawn_leaves_layout_unchanged() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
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
        h.settle();
        assert_eq!(h.requests(0), [] as [PaneRequest; 0]);
        assert_eq!(h.split(0, Axis::LeftRight, false), P1);
    }

    #[test]
    fn agent_split_pane_is_owned_by_the_agent() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let outcome = h.run(agent(7), split(0, Axis::LeftRight, false));
        assert!(matches!(outcome, Ok(Outcome::PaneCreated { pane: P1 })));
        h.assert_agent_owns(7, 1);
    }

    #[test]
    fn agent_focus_moves_need_dangerous() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let (pane, window) = (split(0, Axis::LeftRight, true), new_window(0, true));
        h.assert_agent_focus_moves_need_allow(pane, window);
    }

    #[test]
    fn exiting_pane_gives_space_to_sibling_and_focus_to_last_active() {
        let (mut h, _rx) =
            Harness::viewing_split(&[(0, Axis::LeftRight, true), (1, Axis::TopBottom, true)]);
        set_active(h.window_of_mut(0), P0);
        assert_eq!(h.window_of(0).last_panes.previous(), Some(P2));
        for pane in 0..3 {
            h.requests(pane);
        }
        h.window_of_mut(0).zoomed = true;
        assert!(!h.state.pane_exited(P0));
        h.settle();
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
    fn closing_the_active_pane_leaves_the_one_used_before_it_as_last() {
        let (mut h, _rx) = Harness::viewing_three_panes();
        h.run(human(1), kill(2)).unwrap();
        assert_eq!(h.focus_of(0), (P1, Some(P0)));
        let last = Command::SelectPane {
            window: h.window_of(0).id,
            origin: None,
            target: PaneTarget::Last,
        };
        h.assert_selects(&[(last, Outcome::PaneSelected { pane: P0 })]);
    }

    #[test]
    fn closing_pane_after_pane_goes_back_by_use_not_by_place() {
        let (mut h, _rx) = Harness::viewing_split(&[
            (0, Axis::LeftRight, false),
            (1, Axis::LeftRight, false),
            (2, Axis::LeftRight, false),
        ]);
        for pane in [3, 1, 2] {
            h.human_selects(pane);
        }
        for (closed, focus) in [(P2, (P1, Some(P3))), (P1, (P3, Some(P0))), (P3, (P0, None))] {
            h.state.pane_exited(closed);
            assert_eq!(h.focus_of(0), focus);
        }
    }

    #[test]
    fn closing_the_last_pane_makes_the_one_used_before_it_the_last() {
        let (mut h, _rx) = Harness::viewing_three_panes();
        h.state.pane_exited(P1);
        assert_eq!(h.focus_of(0), (P2, Some(P0)));
    }

    #[test]
    fn output_from_an_exited_pane_is_ignored() {
        let (mut h, mut rx) = Harness::viewing(INPUT_BACKLOG);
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
        let (mut h, mut rx) = Harness::viewing(INPUT_BACKLOG);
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
        let (mut h, mut rx) = Harness::viewing_sized(INPUT_BACKLOG, Size::new(7, 1));
        h.splits(&[
            (0, Axis::LeftRight, false),
            (0, Axis::LeftRight, false),
            (1, Axis::LeftRight, false),
        ]);
        h.settle();
        let one = Size::new(1, 1);
        for pane in 0..4 {
            assert_eq!(h.pane(pane).size, one);
        }
        h.assert_too_small_to_split();
        h.resize(1, Size::new(2, 1)).unwrap();
        assert_eq!(h.window_of(0).layout.size(), Size::new(7, 1));
        h.settle();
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
        assert!(matches!(
            h.run(human(0), cmd),
            Ok(Outcome::InputSent { .. })
        ));

        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.run(agent(1), split(0, Axis::LeftRight, false)).unwrap();
        let own = typing(&h, 1);
        assert!(matches!(
            h.run(agent(1), own),
            Ok(Outcome::InputSent { .. })
        ));
        assert_eq!(h.requests(1), [PaneRequest::Write(b"ls".to_vec())]);

        let mut h = typing_anywhere();
        let cmd = typing(&h, 0);
        assert!(matches!(
            h.run(agent(1), cmd),
            Ok(Outcome::InputSent { .. })
        ));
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
        h.settle();
        assert_eq!(h.requests(0), [PaneRequest::Resize(Size::new(80, 24))]);
        assert!(matches!(
            h.run(human(1), kill(1)),
            Err(CommandError::PaneNotFound(P1))
        ));
    }

    /// A person's `%0` beside agent 7's `%1`, which the person has selected.
    fn agent_7_pane_selected() -> (Harness, OutboxReceiver) {
        let (mut h, rx) = Harness::viewing(INPUT_BACKLOG);
        assert_eq!(h.agent_split(7, 0), P1);
        h.human_selects(1);
        (h, rx)
    }

    #[test]
    fn agent_kill_pane_closes_its_own_panes_only() {
        let (mut h, _rx) = agent_7_pane_selected();
        let stolen = h.run(agent(8), kill(1));
        assert_eq!(denied_kind(&stolen), Some(CommandKind::KillPane));
        let a_persons = h.run(agent(7), kill(0));
        assert_eq!(denied_kind(&a_persons), Some(CommandKind::KillPane));
        assert_eq!(h.run(agent(7), kill(1)).ok(), Some(Outcome::PaneKilled));
        assert_eq!(h.focus_of(0), (P0, None));
        h.state.config.policy =
            Policy::with_dangerous([CommandKind::KillPane], InputMode::OwnPanes);
        assert_eq!(h.run(agent(7), kill(0)).ok(), Some(Outcome::PaneKilled));
    }

    #[test]
    fn agent_own_pane_kinds_on_an_unknown_pane_are_denied() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let unknown = PaneId(9);
        let resize = Command::ResizePane {
            pane: unknown,
            direction: Direction::Left,
            cells: 1,
        };
        let break_out = Command::BreakPane {
            pane: unknown,
            to: None,
            focus: false,
        };
        for cmd in [kill(9), scroll(9, 1), resize, break_out] {
            let kind = cmd.kind();
            assert_eq!(denied_kind(&h.run(agent(7), cmd)), Some(kind));
        }
    }

    #[test]
    fn agent_scroll_pane_only_scrolls_its_own_panes() {
        let mut h = with_history();
        assert_eq!(h.agent_split(7, 0), P1);
        let a_persons = h.run(agent(7), scroll(0, 5));
        assert_eq!(denied_kind(&a_persons), Some(CommandKind::ScrollPane));
        assert_eq!(h.pane(0).screen.scroll_position().0, 0);
        assert_eq!(
            h.run(agent(7), scroll(1, 0)).ok(),
            Some(Outcome::PaneScrolled)
        );
    }

    #[test]
    fn agent_if_pane_command_checked_as_its_branch() {
        let (mut h, _rx) = agent_7_pane_selected();
        let binding = Binding::IfPaneCommand {
            pattern: PanePattern::new("^nvim$").unwrap(),
            then: Box::new(Binding::KillPane(None)),
            otherwise: Some(Box::new(Binding::stepping(PaneTarget::Next))),
        };
        let focus = h.state.focus(ClientId(1)).unwrap();
        let run_as_agent = |h: &mut Harness, process: &str| {
            *h.foreground.lock().unwrap() = Some(process.to_owned());
            let requester = Requester::Attached(ClientId(1));
            let action = h.state.action_for(&binding, requester, focus).unwrap();
            h.run(agent(7), action.without_asking().unwrap().unwrap())
        };
        let denied = run_as_agent(&mut h, "zsh");
        assert_eq!(
            denied_kind(&denied),
            Some(CommandKind::SelectPane),
            "{denied:?}"
        );
        let allowed = run_as_agent(&mut h, "nvim");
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

    /// Client 1 attached to session `a`, whose pane `%0` has a backlog of
    /// one byte, already full.
    fn at_bound(policy: Policy) -> Harness {
        let (mut h, _outbox) = Harness::viewing_under(policy, 1, Size::new(80, 24));
        h.run(human(1), type_into(0)).unwrap();
        h
    }

    fn type_keys(h: &mut Harness, bytes: &[u8]) -> Result<(), CommandError> {
        h.state.run_read(ClientId(1), bytes)
    }

    #[test]
    fn refused_typing_is_reported_on_screen() {
        let mut h = at_bound(Policy::safe());
        assert!(matches!(
            type_keys(&mut h, b"y"),
            Err(CommandError::PaneBusy(P0))
        ));
        assert_eq!(h.shown(1).as_deref(), Some("pane %0 is busy"));
    }

    #[test]
    fn a_flood_of_refused_input_leaves_one_message_showing() {
        let mut h = at_bound(Policy::safe());
        for _ in 0..100 {
            assert!(matches!(
                type_keys(&mut h, b"y"),
                Err(CommandError::PaneBusy(_))
            ));
        }
        assert_eq!(h.shown(1).as_deref(), Some("pane %0 is busy"));
        h.requests(0);
        assert!(type_keys(&mut h, b"z").is_ok());
        h.clock.advance(Duration::from_millis(750));
        h.state.on_deadline();
        assert_eq!(h.shown(1), None, "none was behind it");
    }

    #[test]
    fn a_refusal_is_not_shown_to_a_client_that_detached() {
        let mut h = at_bound(Policy::safe());
        assert!(matches!(
            type_keys(&mut h, b"y\x02d"),
            Err(CommandError::PaneBusy(_))
        ));
        assert!(h.state.focus(ClientId(1)).is_none());
        assert_eq!(h.shown(1), None);
        let h = after_failing(b"\x02;\x02d");
        assert!(h.state.focus(ClientId(1)).is_none());
        assert_eq!(h.shown(1), None);
    }

    /// A harness at the bound whose client typed `keys`, which fail with
    /// `last-pane`'s error.
    fn after_failing(keys: &[u8]) -> Harness {
        let mut h = at_bound(Policy::safe());
        assert!(matches!(
            type_keys(&mut h, keys),
            Err(CommandError::NoLastPane)
        ));
        h
    }

    #[test]
    fn a_failed_binding_is_reported_on_screen() {
        let h = after_failing(b"\x02;");
        assert_eq!(h.shown(1).as_deref(), Some("no last pane"));
    }

    #[test]
    fn a_failed_binding_outranks_the_busy_notice_in_its_batch() {
        for keys in [&b"y\x02;"[..], &b"\x02;y"[..]] {
            assert_eq!(
                after_failing(keys).shown(1).as_deref(),
                Some("no last pane")
            );
        }
    }

    fn typed_into_a_closed_terminal(keys: &[u8]) -> (Harness, Result<(), CommandError>) {
        let (mut h, _outbox) = Harness::viewing_under(Policy::safe(), 1, Size::new(80, 24));
        h.receivers.lock().unwrap().remove(&P0);
        let result = type_keys(&mut h, keys);
        (h, result)
    }

    #[test]
    fn typing_into_a_pane_whose_terminal_is_closed_says_so() {
        let (h, result) = typed_into_a_closed_terminal(b"y");
        let refused = result.unwrap_err().to_string();
        assert_eq!(refused, "the terminal of pane %0 is closed");
        assert_eq!(h.shown(1), None);
    }

    #[test]
    fn a_failed_binding_outranks_typing_into_a_closed_terminal() {
        let (h, result) = typed_into_a_closed_terminal(b"y\x02;");
        assert!(matches!(result, Err(CommandError::NoLastPane)));
        assert_eq!(h.shown(1).as_deref(), Some("no last pane"));
    }

    #[test]
    fn an_agents_failed_command_shows_no_message() {
        let mut h = at_bound(Policy::safe());
        let split = split(9, Axis::LeftRight, false);
        assert!(matches!(
            h.run(agent(1), split),
            Err(CommandError::PaneNotFound(PaneId(9)))
        ));
        assert_eq!(h.shown(1), None);
    }

    #[test]
    fn refused_agent_input_shows_no_message() {
        let agents = flummux_config::Agents {
            input: InputMode::Any,
            ..flummux_config::Agents::default()
        };
        let mut h = at_bound(Policy::from_config(&agents).unwrap());
        assert!(matches!(
            h.run(agent(1), type_into(0)),
            Err(CommandError::PaneBusy(P0))
        ));
        assert!(matches!(
            h.run(human(1), type_into(0)),
            Err(CommandError::PaneBusy(P0))
        ));
        assert_eq!(h.shown(1), None);
    }
}
