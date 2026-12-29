//! Moving a pane beside another, in its own window or another: `join-pane`
//! and `move-pane`.

use super::panes::{layout_error, set_active, withdraw};
use super::windows::select;
use super::{PaneLoc, State};
use crate::command::{Axis, CommandError, Outcome};
use crate::layout::{Layout, Removal};
use crate::model::{Pane, PaneId, Window};

impl State {
    /// Puts `pane` right of or below `beside`, which is split, in `beside`'s
    /// window. The pane's own window closes if it held nothing else, and
    /// that window's session if it held no other window. Every check is made
    /// before anything changes.
    pub(super) fn join_pane(
        &mut self,
        pane: PaneId,
        beside: PaneId,
        axis: Axis,
        focus: bool,
    ) -> Result<Outcome, CommandError> {
        if pane == beside {
            return Err(CommandError::SamePane);
        }
        let (from, _) = self.laid_out(pane)?;
        let (to, _) = self.laid_out(beside)?;
        let layout = self.joined_layout(from, to, pane, beside, axis)?;
        let emptied = self.move_between(from, to, pane)?;
        self.arrange_joined(to, layout, pane, focus)?;
        if emptied {
            self.remove_window(from);
        }
        self.mark_dirty(from.session);
        self.mark_dirty(to.session);
        Ok(Outcome::PaneJoined)
    }

    /// Where `pane` is, and how many panes its window's layout holds.
    /// `PaneNotFound` if its window's pane map or layout lacks it.
    pub(super) fn laid_out(&self, pane: PaneId) -> Result<(PaneLoc, usize), CommandError> {
        let loc = self.locate(pane).ok_or(CommandError::PaneNotFound(pane))?;
        let window = self.window(loc).ok_or(CommandError::PaneNotFound(pane))?;
        let in_layout = window.layout.panes();
        if !window.panes.contains_key(&pane) || !in_layout.contains(&pane) {
            return Err(CommandError::PaneNotFound(pane));
        }
        Ok((loc, in_layout.len()))
    }

    /// The layout of `to`'s window with `pane` split off `beside`. Within one
    /// window the pane is first taken out of the layout, so `beside` splits
    /// the space the removal left it.
    fn joined_layout(
        &self,
        from: PaneLoc,
        to: PaneLoc,
        pane: PaneId,
        beside: PaneId,
        axis: Axis,
    ) -> Result<Layout, CommandError> {
        let window = self.window(to).ok_or_else(|| vanished(beside))?;
        let mut layout = window.layout.clone();
        if from == to && layout.remove(pane) != Removal::Removed {
            return Err(CommandError::PaneNotFound(pane));
        }
        layout.split(beside, pane, axis).map_err(layout_error)?;
        Ok(layout)
    }

    /// Moves `pane` from the window at `from` into the one at `to`, which is
    /// a no-op within one window. Returns whether the move left its old
    /// window without a pane, for the caller to close.
    fn move_between(
        &mut self,
        from: PaneLoc,
        to: PaneLoc,
        pane: PaneId,
    ) -> Result<bool, CommandError> {
        if from == to {
            return Ok(false);
        }
        let source = self.window_mut(from).ok_or_else(|| vanished(pane))?;
        let (taken, emptied) = take_out(source, pane)?;
        let target = self.window_mut(to).ok_or_else(|| vanished(pane))?;
        target.panes.insert(pane, taken);
        Ok(emptied)
    }

    /// Installs `layout`, which holds `pane`, as the layout of the window at
    /// `to`, unzoomed. With `focus`, `pane` becomes its active pane and the
    /// window its session's active window.
    fn arrange_joined(
        &mut self,
        to: PaneLoc,
        layout: Layout,
        pane: PaneId,
        focus: bool,
    ) -> Result<(), CommandError> {
        let window = self.window_mut(to).ok_or_else(|| vanished(pane))?;
        window.layout = layout;
        window.zoomed = false;
        if focus {
            set_active(window, pane);
            select(self.session_mut(to.session)?, to.window);
        }
        Ok(())
    }
}

/// Takes `pane` out of `window`, which holds it, and reports whether the
/// window is now empty. Unlike [`withdraw`] it takes a window's only pane
/// too, leaving the window for its caller to close.
pub(super) fn take_out(window: &mut Window, pane: PaneId) -> Result<(Pane, bool), CommandError> {
    match withdraw(window, pane) {
        (Removal::Removed, Some(taken)) => Ok((taken, false)),
        (Removal::Last, _) => window
            .panes
            .remove(&pane)
            .map(|taken| (taken, true))
            .ok_or(CommandError::PaneNotFound(pane)),
        (removal, _) => {
            tracing::error!(%pane, ?removal, "a pane that was checked is not in its window");
            Err(CommandError::PaneNotFound(pane))
        }
    }
}

/// The error for a window that was found a moment ago and is gone: a bug.
fn vanished(pane: PaneId) -> CommandError {
    tracing::error!(%pane, "a window that was checked is gone");
    CommandError::PaneNotFound(pane)
}

#[cfg(test)]
mod tests {
    use flummux_config::InputMode;
    use flummux_protocol::{DetachReason, ServerMessage, Size};

    use super::super::harness::{
        Command, Harness, INPUT_BACKLOG, P0, P1, P2, P3, Policy, agent, denied_kind, drain, human,
    };
    use crate::command::{Actor, Axis, CommandError, CommandKind, Outcome, WindowTarget};
    use crate::model::{PaneId, SessionId, WindowId};
    use crate::outbox::OutboxReceiver;

    const W0: WindowId = WindowId(0);
    const W1: WindowId = WindowId(1);

    fn join(pane: u32, beside: u32, axis: Axis, focus: bool) -> Command {
        Command::JoinPane {
            pane: PaneId(pane),
            beside: PaneId(beside),
            axis,
            focus,
        }
    }

    fn zoom(window: WindowId) -> Command {
        Command::ZoomPane { window, pane: None }
    }

    fn assert_joined(h: &mut Harness, actor: Actor, command: Command) {
        let outcome = h.run(actor, command);
        assert_eq!(outcome.ok(), Some(Outcome::PaneJoined));
    }

    fn joins(h: &mut Harness, pane: u32, beside: u32, axis: Axis, focus: bool) {
        assert_joined(h, human(1), join(pane, beside, axis, focus));
    }

    fn assert_denied_as(h: &mut Harness, actor: Actor, command: Command, kind: CommandKind) {
        let outcome = h.run(actor, command);
        assert_eq!(denied_kind(&outcome), Some(kind));
    }

    /// `@0` holding `%0`, and `@1` holding `%1` and `%2`, which is the active
    /// pane of `@1` if `focus_split`; the session shows `@1` if `show_second`.
    fn two_windows(show_second: bool, focus_split: bool) -> (Harness, OutboxReceiver) {
        let (mut h, rx) = Harness::viewing(INPUT_BACKLOG);
        h.new_window(0, show_second);
        h.split(1, Axis::LeftRight, focus_split);
        (h, rx)
    }

    /// The panes in the layout of the window holding `%pane`.
    fn assert_panes<const N: usize>(h: &Harness, pane: u32, panes: [PaneId; N]) {
        assert_eq!(h.window_of(pane).layout.panes(), panes);
    }

    /// Runs the join as the person, which must fail, and checks it left the
    /// layout of `@0` as it was.
    fn failed_join(h: &mut Harness, pane: u32, beside: u32) -> CommandError {
        let before = h.window_of(0).layout.clone();
        let outcome = h.run(human(1), join(pane, beside, Axis::LeftRight, true));
        assert_eq!(h.window_of(0).layout, before);
        outcome.unwrap_err()
    }

    fn assert_shows_first_window(h: &Harness, focus: (PaneId, Option<PaneId>)) {
        assert_eq!(h.focus_of(0), focus);
        assert_eq!(h.session(0).active, W0);
    }

    #[test]
    fn join_pane_moves_a_pane_beside_another_windows_pane() {
        let (mut h, _rx) = two_windows(false, false);
        joins(&mut h, 2, 0, Axis::TopBottom, false);
        assert_panes(&h, 0, [P0, P2]);
        assert_panes(&h, 1, [P1]);
        assert_shows_first_window(&h, (P0, None));
    }

    #[test]
    fn join_pane_focus_makes_the_moved_pane_and_its_window_active() {
        let (mut h, _rx) = two_windows(true, false);
        joins(&mut h, 2, 0, Axis::LeftRight, true);
        assert_shows_first_window(&h, (P2, Some(P0)));
        assert_panes(&h, 1, [P1]);
    }

    #[test]
    fn join_pane_of_a_windows_only_pane_closes_that_window() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.new_window(0, true);
        joins(&mut h, 1, 0, Axis::LeftRight, false);
        assert!(!h.session(0).windows.contains_key(&W1));
        assert_eq!(h.session(0).active, W0);
        assert_eq!(h.session(0).last_windows.previous(), None);
        assert_panes(&h, 0, [P0, P1]);
    }

    #[test]
    fn join_pane_of_a_sessions_last_pane_ends_that_session() {
        let (mut h, mut rx1) = Harness::viewing(INPUT_BACKLOG);
        h.create(Some("b"));
        let mut rx2 = h.client(2, 80, 24);
        h.attach(2, Some("b")).unwrap();
        joins(&mut h, 1, 0, Axis::LeftRight, false);
        let detached = ServerMessage::Detached {
            reason: DetachReason::SessionExited,
        };
        assert!(drain(&mut rx2).contains(&detached));
        assert!(!drain(&mut rx1).contains(&detached));
        assert_eq!(h.state.sessions.len(), 1);
        assert_panes(&h, 0, [P0, P1]);
    }

    #[test]
    fn move_pane_within_a_window_takes_the_pane_out_before_splitting() {
        let (mut h, _rx) =
            Harness::viewing_split(&[(0, Axis::LeftRight, false), (1, Axis::TopBottom, false)]);
        joins(&mut h, 0, 2, Axis::LeftRight, false);
        let layout = &h.window_of(0).layout;
        assert_eq!(layout.panes(), [P1, P2, P0]);
        let cols = |pane| layout.rect_of(pane).unwrap().cols;
        assert_eq!(cols(P2) + cols(P0) + 1, 80);
    }

    #[test]
    fn move_pane_d_of_the_active_pane_keeps_it_active() {
        let (mut h, _rx) = Harness::viewing_split(&[(0, Axis::LeftRight, false)]);
        joins(&mut h, 0, 1, Axis::TopBottom, false);
        assert_panes(&h, 0, [P1, P0]);
        assert_shows_first_window(&h, (P0, None));
    }

    #[test]
    fn move_pane_focus_within_a_window_makes_it_the_active_pane() {
        let (mut h, _rx) = Harness::viewing_split(&[(0, Axis::LeftRight, false)]);
        joins(&mut h, 1, 0, Axis::TopBottom, true);
        assert_eq!(h.focus_of(0), (P1, Some(P0)));
    }

    #[test]
    fn join_pane_of_the_active_pane_refocuses_its_old_window() {
        let (mut h, _rx) = two_windows(false, true);
        assert_eq!(h.focus_of(1), (P2, Some(P1)));
        joins(&mut h, 2, 0, Axis::LeftRight, false);
        assert_eq!(h.focus_of(1), (P1, None));
    }

    #[test]
    fn joining_away_the_active_pane_leaves_the_older_one_as_last() {
        let (mut h, _rx) = Harness::viewing_three_panes();
        h.new_window(0, false);
        joins(&mut h, 2, 3, Axis::LeftRight, false);
        assert_eq!(h.focus_of(0), (P1, Some(P0)));
        assert_eq!(h.focus_of(3), (P3, None));
    }

    #[test]
    fn a_pane_that_left_and_came_back_is_not_the_last_one() {
        let (mut h, _rx) = Harness::viewing_split(&[(0, Axis::LeftRight, true)]);
        h.new_window(0, false);
        joins(&mut h, 0, 2, Axis::LeftRight, false);
        joins(&mut h, 0, 1, Axis::LeftRight, false);
        assert_eq!(h.focus_of(1), (P1, None));
    }

    #[test]
    fn joining_away_a_windows_only_pane_goes_back_by_use() {
        for (focus, expected) in [(false, (W1, Some(W0))), (true, (W0, Some(W1)))] {
            let (mut h, _rx) = Harness::viewing_three_windows();
            joins(&mut h, 2, 0, Axis::LeftRight, focus);
            assert_eq!(h.window_focus(0), expected, "focus: {focus}");
        }
    }

    #[test]
    fn join_pane_unzooms_both_windows() {
        let (mut h, _rx) = two_windows(false, false);
        h.split(0, Axis::LeftRight, false);
        h.run(human(1), zoom(W0)).unwrap();
        h.run(
            human(1),
            Command::SelectWindow {
                session: SessionId(0),
                target: WindowTarget::Index(1),
            },
        )
        .unwrap();
        h.run(human(1), zoom(W1)).unwrap();
        assert!(h.window_of(0).zoomed && h.window_of(1).zoomed);
        joins(&mut h, 2, 0, Axis::LeftRight, false);
        assert!(!h.window_of(0).zoomed && !h.window_of(1).zoomed);
        assert_panes(&h, 0, [P0, P2, P3]);
    }

    #[test]
    fn join_pane_of_one_pane_beside_itself_changes_nothing() {
        let (mut h, _rx) = Harness::viewing_split(&[(0, Axis::LeftRight, false)]);
        let error = failed_join(&mut h, 1, 1);
        assert!(matches!(error, CommandError::SamePane));
        assert_eq!(
            error.to_string(),
            "source and target panes must be different"
        );
    }

    #[test]
    fn join_pane_of_a_missing_pane_changes_nothing() {
        let (mut h, _rx) = Harness::viewing_split(&[(0, Axis::LeftRight, false)]);
        for (pane, beside) in [(9, 0), (0, 9)] {
            let error = failed_join(&mut h, pane, beside);
            assert!(matches!(error, CommandError::PaneNotFound(PaneId(9))));
        }
    }

    #[test]
    fn join_pane_missing_from_its_layout_changes_nothing() {
        let (mut h, _rx) = Harness::viewing_split(&[(0, Axis::LeftRight, false)]);
        h.new_window(0, false);
        h.window_of_mut(0).layout.remove(P1);
        let outcome = h.run(human(1), join(1, 2, Axis::LeftRight, true));
        assert!(matches!(outcome, Err(CommandError::PaneNotFound(P1))));
        assert!(h.window_of(0).panes.contains_key(&P1));
        assert_panes(&h, 2, [P2]);
    }

    #[test]
    fn join_pane_beside_a_pane_too_small_to_split_changes_nothing() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.new_window(0, true);
        h.window_of_mut(0).layout.set_size(Size::new(2, 24));
        let before = (h.window_of(0).layout.clone(), h.window_of(1).layout.clone());
        let outcome = h.run(human(1), join(1, 0, Axis::LeftRight, true));
        assert!(matches!(outcome, Err(CommandError::PaneTooSmall(P0))));
        assert_eq!(
            outcome.unwrap_err().to_string(),
            "pane %0 is too small to split"
        );
        assert!(h.session(0).windows.contains_key(&W1));
        assert_eq!(h.window_of(0).layout, before.0);
        assert_eq!(h.window_of(1).layout, before.1);
        assert_eq!(h.session(0).active, W1);
    }

    #[test]
    fn a_joined_pane_stays_its_creators() {
        let (mut h, _rx) = Harness::viewing_agent_split();
        h.new_window(0, false);
        joins(&mut h, 1, 2, Axis::LeftRight, false);
        assert_panes(&h, 1, [P2, P1]);
        let stolen = Command::KillPane { pane: P1 };
        assert_denied_as(&mut h, agent(8), stolen, CommandKind::KillPane);
        let scroll = Command::ScrollPane { pane: P1, lines: 0 };
        assert_eq!(h.run(agent(7), scroll).ok(), Some(Outcome::PaneScrolled));
    }

    /// Agent 7's `%1` beside the person's `%0`, and the person's `%2` alone
    /// in window `@1`.
    fn agent_pane_and_a_persons_window() -> (Harness, OutboxReceiver) {
        let (mut h, rx) = Harness::viewing_agent_split();
        h.new_window(0, false);
        (h, rx)
    }

    fn allowing(kinds: impl IntoIterator<Item = CommandKind>) -> Policy {
        Policy::with_dangerous(kinds, InputMode::OwnPanes)
    }

    #[test]
    fn agent_join_pane_of_its_own_pane_is_allowed_of_a_persons_denied_until_listed() {
        let (mut h, _rx) = agent_pane_and_a_persons_window();
        assert_joined(&mut h, agent(7), join(1, 2, Axis::LeftRight, false));
        assert_panes(&h, 2, [P2, P1]);
        let into_an_agents = join(0, 1, Axis::LeftRight, false);
        assert_denied_as(&mut h, agent(7), into_an_agents, CommandKind::JoinPane);
        assert_panes(&h, 0, [P0]);
        assert_panes(&h, 1, [P2, P1]);
        h.state.config.policy = allowing([CommandKind::JoinPane]);
        assert_joined(&mut h, agent(7), join(0, 1, Axis::LeftRight, false));
        assert_panes(&h, 1, [P2, P1, P0]);
    }

    #[test]
    fn agent_join_pane_that_focuses_needs_pane_focus_and_window_focus() {
        let (mut h, _rx) = agent_pane_and_a_persons_window();
        let focusing = || join(1, 2, Axis::LeftRight, true);
        assert_denied_as(&mut h, agent(7), focusing(), CommandKind::SelectPane);
        h.state.config.policy = allowing([CommandKind::SelectPane]);
        assert_denied_as(&mut h, agent(7), focusing(), CommandKind::SelectWindow);
        assert_panes(&h, 0, [P0, P1]);
        assert_panes(&h, 2, [P2]);
        h.state.config.policy = allowing([CommandKind::SelectPane, CommandKind::SelectWindow]);
        assert_joined(&mut h, agent(7), focusing());
        assert_eq!(h.focus_of(2), (P1, Some(P2)));
        assert_eq!(h.session(0).active, h.window_of(2).id);
    }

    #[test]
    fn agent_join_pane_that_unzooms_a_persons_zoomed_window_needs_pane_zoom() {
        let (mut h, _rx) = agent_pane_and_a_persons_window();
        h.split(2, Axis::LeftRight, false);
        h.run(human(1), zoom(W1)).unwrap();
        let unzooming = || join(1, 2, Axis::LeftRight, false);
        assert_denied_as(&mut h, agent(7), unzooming(), CommandKind::ZoomPane);
        assert_panes(&h, 0, [P0, P1]);
        assert!(h.window_of(2).zoomed);
        h.run(human(1), zoom(W1)).unwrap();
        h.run(human(1), zoom(W0)).unwrap();
        assert_denied_as(&mut h, agent(7), unzooming(), CommandKind::ZoomPane);
        assert_panes(&h, 0, [P0, P1]);
        assert!(h.window_of(0).zoomed);
        h.state.config.policy = allowing([CommandKind::ZoomPane]);
        assert_joined(&mut h, agent(7), unzooming());
        assert!(!h.window_of(0).zoomed);
    }
}
