//! Selecting, resizing and zooming the panes of a window.

use super::State;
use super::panes::{layout_error, set_active};
use crate::command::{CommandError, Direction, Outcome, PaneTarget};
use crate::model::{PaneId, Window, WindowId};

impl State {
    pub(super) fn select_pane(
        &mut self,
        window: WindowId,
        origin: Option<PaneId>,
        target: PaneTarget,
    ) -> Result<Outcome, CommandError> {
        let (session, found) = self.window_by_id_mut(window)?;
        let pane = resolve_pane(found, origin, target)?;
        if pane != found.active {
            found.zoomed = false;
            set_active(found, pane);
            self.mark_dirty(session);
        }
        Ok(Outcome::PaneSelected { pane })
    }

    pub(super) fn resize_pane(
        &mut self,
        pane: PaneId,
        direction: Direction,
        cells: u16,
    ) -> Result<Outcome, CommandError> {
        let (loc, window) = self.pane_window_mut(pane)?;
        window
            .layout
            .resize_pane(pane, direction, cells)
            .map_err(layout_error)?;
        window.zoomed = false;
        self.mark_dirty(loc.session);
        Ok(Outcome::PaneResized)
    }

    /// Zooms `window`, on `pane` if one is given, or unzooms it if it is
    /// zoomed on any pane.
    pub(super) fn zoom_pane(
        &mut self,
        window: WindowId,
        pane: Option<PaneId>,
    ) -> Result<Outcome, CommandError> {
        let (session, found) = self.window_by_id_mut(window)?;
        let pane = pane.unwrap_or(found.active);
        if !found.panes.contains_key(&pane) {
            return Err(CommandError::PaneNotFound(pane));
        }
        if found.panes.len() < 2 {
            return Ok(Outcome::ZoomToggled { zoomed: false });
        }
        found.zoomed = !found.zoomed;
        let zoomed = found.zoomed;
        if zoomed && pane != found.active {
            set_active(found, pane);
        }
        self.mark_dirty(session);
        Ok(Outcome::ZoomToggled { zoomed })
    }
}

/// The pane of `window` that `target` names. Relative targets start from
/// `origin` if it is in the window, else from the active pane. Moving off the
/// edge of a one-pane window, or towards a side with no pane, stays on the
/// active one.
fn resolve_pane(
    window: &Window,
    origin: Option<PaneId>,
    target: PaneTarget,
) -> Result<PaneId, CommandError> {
    let (active, layout) = (window.active, &window.layout);
    let from = origin.filter(|pane| window.panes.contains_key(pane));
    let from = from.unwrap_or(active);
    match target {
        PaneTarget::Id(pane) => window
            .panes
            .contains_key(&pane)
            .then_some(pane)
            .ok_or(CommandError::PaneNotFound(pane)),
        PaneTarget::Towards(direction) => Ok(layout.neighbour(from, direction).unwrap_or(active)),
        PaneTarget::Next => Ok(layout.next(from).unwrap_or(active)),
        PaneTarget::Previous => Ok(layout.previous(from).unwrap_or(active)),
        PaneTarget::Last => window.last_panes.previous().ok_or(CommandError::NoLastPane),
    }
}

#[cfg(test)]
mod tests {
    use crate::outbox::OutboxReceiver;
    use flummux_config::InputMode;
    use flummux_protocol::Size;

    use super::super::harness::{
        Command, Harness, INPUT_BACKLOG, P0, P1, P2, PaneRequest, Policy, agent, denied_kind,
        human, side_by_side, split,
    };
    use super::*;
    use crate::command::{Axis, CommandKind, WindowTarget};
    use crate::model::SessionId;

    const W0: WindowId = WindowId(0);
    const NOTHING: [PaneRequest; 0] = [];

    /// Panes `%0` (left), `%1` (top right) and `%2` (bottom right) in
    /// window `@0`, with `%0` active and every request so far drained.
    fn three() -> (Harness, OutboxReceiver) {
        let (h, rx) =
            Harness::viewing_split(&[(0, Axis::LeftRight, false), (1, Axis::TopBottom, false)]);
        for pane in 0..3 {
            h.requests(pane);
        }
        (h, rx)
    }

    /// `%0` and `%1` side by side in the active window `@0`, and `%2` alone
    /// in window `@1`, with `%0` active.
    fn two_windows() -> (Harness, OutboxReceiver) {
        let (mut h, rx) = Harness::viewing_split(&[(0, Axis::LeftRight, false)]);
        h.new_window(0, false);
        (h, rx)
    }

    /// `%0` and the active `%1` side by side in window `@0`, with every
    /// request so far drained and no frame owed.
    fn pair() -> (Harness, OutboxReceiver) {
        let (mut h, rx) = Harness::viewing_split(&[(0, Axis::LeftRight, true)]);
        h.requests(0);
        h.requests(1);
        h.state.render_dirty();
        (h, rx)
    }

    /// [`pair`], zoomed.
    fn zoomed_pair() -> (Harness, OutboxReceiver) {
        let (mut h, rx) = pair();
        assert_eq!(zoom(&mut h, W0).ok(), Some(zoomed(true)));
        h.state.render_dirty();
        h.requests(1);
        (h, rx)
    }

    /// Selects `target` in window `@0`.
    fn select(target: PaneTarget) -> Command {
        Command::SelectPane {
            window: W0,
            origin: None,
            target,
        }
    }

    /// Selecting `target` in window `@0`, which should select `pane`.
    fn to(target: PaneTarget, pane: PaneId) -> (Command, Outcome) {
        (select(target), Outcome::PaneSelected { pane })
    }

    fn zoom(h: &mut Harness, window: WindowId) -> Result<Outcome, CommandError> {
        h.run(human(1), Command::ZoomPane { window, pane: None })
    }

    /// Zooms window `@0` on `pane`, or unzooms it.
    fn zoom_on(h: &mut Harness, pane: PaneId) -> Result<Outcome, CommandError> {
        let cmd = Command::ZoomPane {
            window: W0,
            pane: Some(pane),
        };
        h.run(human(1), cmd)
    }

    fn zoomed(zoomed: bool) -> Outcome {
        Outcome::ZoomToggled { zoomed }
    }

    /// Moves a border of `%pane` right by `cells`.
    fn widen(h: &mut Harness, pane: u32, cells: u16) -> Result<Outcome, CommandError> {
        let cmd = Command::ResizePane {
            pane: PaneId(pane),
            direction: Direction::Right,
            cells,
        };
        h.run(human(1), cmd)
    }

    fn resized(cols: u16, rows: u16) -> [PaneRequest; 1] {
        [PaneRequest::Resize(Size::new(cols, rows))]
    }

    /// Asserts that window `@0` is not zoomed and that `%1` was resized to
    /// `cols`x`rows` since its requests were last drained.
    fn assert_unzoomed(h: &Harness, cols: u16, rows: u16) {
        assert!(!h.window_of(0).zoomed);
        assert_eq!(h.requests(1), resized(cols, rows));
    }

    /// The message of the error `result` holds.
    fn error(result: Result<Outcome, CommandError>) -> String {
        result.map_or_else(|err| err.to_string(), |ok| format!("succeeded: {ok:?}"))
    }

    #[test]
    fn select_pane_towards_uses_layout_neighbour() {
        let (mut h, _rx) = three();
        h.state.render_dirty();
        h.assert_selects(&[to(PaneTarget::Towards(Direction::Up), P0)]);
        assert_eq!(h.focus_of(0), (P0, None));
        assert!(!h.session(0).dirty);
        h.assert_selects(&[to(PaneTarget::Towards(Direction::Right), P1)]);
        assert_eq!(h.focus_of(0), (P1, Some(P0)));
        assert!(h.session(0).dirty);
        h.assert_selects(&[
            to(PaneTarget::Towards(Direction::Down), P2),
            to(PaneTarget::Towards(Direction::Up), P1),
            to(PaneTarget::Towards(Direction::Left), P0),
        ]);
    }

    #[test]
    fn select_pane_next_and_previous_wrap_in_layout_order() {
        let (mut h, _rx) = three();
        let (forward, back) = (PaneTarget::Next, PaneTarget::Previous);
        h.assert_selects(&[to(back, P2), to(back, P1), to(forward, P2), to(forward, P0)]);
        let (mut one, _rx) = Harness::viewing(INPUT_BACKLOG);
        one.assert_selects(&[to(forward, P0), to(back, P0)]);
        assert_eq!(one.focus_of(0), (P0, None));
    }

    #[test]
    fn select_pane_last_toggles_and_errors_without_one() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let last = select(PaneTarget::Last);
        assert_eq!(error(h.run(human(1), last.clone())), "no last pane");
        h.split(0, Axis::LeftRight, false);
        assert_eq!(error(h.run(human(1), last)), "no last pane");
        h.assert_selects(&[to(PaneTarget::Id(P1), P1), to(PaneTarget::Last, P0)]);
        assert_eq!(h.focus_of(0), (P0, Some(P1)));
        h.assert_selects(&[to(PaneTarget::Last, P1)]);
        assert_eq!(h.focus_of(0), (P1, Some(P0)));
    }

    #[test]
    fn select_pane_in_another_window_is_not_found() {
        let (mut h, _rx) = two_windows();
        let elsewhere = select(PaneTarget::Id(P2));
        assert_eq!(error(h.run(human(1), elsewhere)), "can't find pane: %2");
        let unknown = Command::SelectPane {
            window: WindowId(9),
            origin: None,
            target: PaneTarget::Next,
        };
        assert_eq!(error(h.run(human(1), unknown)), "can't find window: @9");
        assert_eq!(h.focus_of(0), (P0, None));
    }

    #[test]
    fn resize_pane_moves_border_and_resizes_both_ptys() {
        let (mut h, _rx) = side_by_side();
        h.state.render_dirty();
        assert_eq!(widen(&mut h, 0, 5).ok(), Some(Outcome::PaneResized));
        h.settle();
        assert_eq!(h.requests(0), resized(45, 24));
        assert_eq!(h.requests(1), resized(34, 24));
        assert!(h.session(0).dirty);
        assert_eq!(error(widen(&mut h, 9, 5)), "can't find pane: %9");
    }

    #[test]
    fn resize_pane_unzooms_only_when_it_succeeds() {
        let (mut h, _rx) = zoomed_pair();
        assert_eq!(error(widen(&mut h, 9, 5)), "can't find pane: %9");
        assert!(h.window_of(0).zoomed);
        h.settle();
        assert_eq!(h.requests(1), NOTHING);
        assert_eq!(widen(&mut h, 1, 5).ok(), Some(Outcome::PaneResized));
        h.settle();
        assert_eq!(h.requests(0), resized(45, 24));
        assert_unzoomed(&h, 34, 24);
    }

    #[test]
    fn zoom_resizes_active_pane_to_window_and_back() {
        let (mut h, _rx) = pair();
        assert_eq!(zoom(&mut h, W0).ok(), Some(zoomed(true)));
        assert!(h.window_of(0).zoomed);
        assert!(h.session(0).dirty);
        h.settle();
        assert_eq!(h.requests(1), resized(80, 24));
        assert_eq!(h.requests(0), NOTHING);
        let view = h.state.view(SessionId(0)).unwrap();
        assert_eq!((view.panes.len(), view.separators.len()), (1, 0));
        assert_eq!(zoom(&mut h, W0).ok(), Some(zoomed(false)));
        assert!(!h.window_of(0).zoomed);
        h.settle();
        assert_eq!(h.requests(1), resized(39, 24));
        assert_eq!(h.requests(0), NOTHING);
        let view = h.state.view(SessionId(0)).unwrap();
        assert_eq!((view.panes.len(), view.separators.len()), (2, 1));
        assert_eq!(error(zoom(&mut h, WindowId(9))), "can't find window: @9");
    }

    #[test]
    fn zoom_single_pane_is_a_noop() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.requests(0);
        h.state.render_dirty();
        for _ in 0..2 {
            assert_eq!(zoom(&mut h, W0).ok(), Some(zoomed(false)));
            assert_eq!(zoom_on(&mut h, P0).ok(), Some(zoomed(false)));
            assert!(!h.window_of(0).zoomed);
        }
        assert!(!h.session(0).dirty);
        h.settle();
        assert_eq!(h.requests(0), NOTHING);
    }

    #[test]
    fn zooming_a_named_pane_makes_it_active_and_unzooming_keeps_the_active_one() {
        let (mut h, _rx) = pair();
        assert_eq!(zoom_on(&mut h, P0).ok(), Some(zoomed(true)));
        assert_eq!(h.focus_of(0), (P0, Some(P1)));
        assert_eq!(zoom_on(&mut h, P1).ok(), Some(zoomed(false)));
        assert_eq!(h.focus_of(0), (P0, Some(P1)));
    }

    #[test]
    fn zooming_a_pane_the_window_lacks_changes_nothing() {
        let (mut h, _rx) = pair();
        assert_eq!(error(zoom_on(&mut h, PaneId(9))), "can't find pane: %9");
        assert!(!h.window_of(0).zoomed);
        assert_eq!(h.focus_of(0).0, P1);
    }

    #[test]
    fn split_and_select_unzoom_first() {
        let (mut h, _rx) = zoomed_pair();
        h.split(1, Axis::TopBottom, false);
        h.settle();
        assert_eq!(h.requests(0), NOTHING);
        assert_unzoomed(&h, 39, 12);

        let (mut h, _rx) = zoomed_pair();
        h.assert_selects(&[to(PaneTarget::Next, P0)]);
        h.settle();
        assert_unzoomed(&h, 39, 24);
    }

    #[test]
    fn selecting_the_active_pane_keeps_the_zoom() {
        let (mut h, _rx) = zoomed_pair();
        for target in [
            PaneTarget::Id(P1),
            PaneTarget::Towards(Direction::Up),
            PaneTarget::Towards(Direction::Down),
        ] {
            h.assert_selects(&[to(target, P1)]);
            assert!(h.window_of(0).zoomed, "{target:?} unzoomed");
        }
        assert!(!h.session(0).dirty);
        h.settle();
        assert_eq!(h.requests(1), NOTHING);
    }

    #[test]
    fn exiting_zoomed_pane_unzooms() {
        let (mut h, _rx) = zoomed_pair();
        assert!(!h.state.pane_exited(P1));
        assert!(!h.window_of(0).zoomed);
        h.settle();
        assert_eq!(h.requests(0), resized(80, 24));

        let (mut h, _rx) =
            Harness::viewing_split(&[(0, Axis::LeftRight, true), (1, Axis::TopBottom, true)]);
        assert_eq!(zoom(&mut h, W0).ok(), Some(zoomed(true)));
        h.settle();
        h.requests(1);
        assert!(!h.state.pane_exited(P2));
        assert_eq!(h.focus_of(0), (P1, Some(P0)));
        h.settle();
        assert_unzoomed(&h, 39, 24);
    }

    #[test]
    fn dispatch_denies_agent_select_pane_and_window_in_safe_mode() {
        let (mut h, _rx) = two_windows();
        let window = Command::SelectWindow {
            session: SessionId(0),
            target: WindowTarget::Next,
        };
        h.assert_agent_focus_moves_need_allow(select(PaneTarget::Id(P1)), window);
    }

    /// Moves a border of `%pane` left by 2 cells.
    fn narrow(pane: PaneId) -> Command {
        Command::ResizePane {
            pane,
            direction: Direction::Left,
            cells: 2,
        }
    }

    #[test]
    fn agent_resize_pane_on_its_own_pane_moves_the_neighbours_border() {
        let (mut h, _rx) = pair();
        assert_eq!(h.agent_split(7, 1), P2);
        h.settle();
        let before = h.pane(1).size;
        assert_eq!(h.run(agent(7), narrow(P2)).ok(), Some(Outcome::PaneResized));
        h.settle();
        assert_eq!(h.pane(1).size, Size::new(before.cols - 2, before.rows));
    }

    #[test]
    fn agent_resize_pane_on_a_persons_pane_needs_allow() {
        let (mut h, _rx) = pair();
        let denied = h.run(agent(7), narrow(P0));
        assert_eq!(denied_kind(&denied), Some(CommandKind::ResizePane));
        assert_eq!(h.pane(0).size, Size::new(40, 24));
        h.state.config.policy =
            Policy::with_dangerous([CommandKind::ResizePane], InputMode::OwnPanes);
        assert_eq!(h.run(agent(7), narrow(P0)).ok(), Some(Outcome::PaneResized));
        h.settle();
        assert_eq!(h.pane(0).size, Size::new(38, 24));
    }

    /// Has agent 7 zoom `window`, on `pane` if one is given, or unzoom it.
    fn agent_zoom(
        h: &mut Harness,
        window: WindowId,
        pane: Option<PaneId>,
    ) -> Result<Outcome, CommandError> {
        h.run(agent(7), Command::ZoomPane { window, pane })
    }

    /// Asserts that [`agent_zoom`] runs and leaves `window` zoomed, or not,
    /// as `zooms` says.
    fn assert_agent_zooms(h: &mut Harness, window: WindowId, pane: Option<PaneId>, zooms: bool) {
        assert_eq!(agent_zoom(h, window, pane).ok(), Some(zoomed(zooms)));
    }

    /// Has agent 7 open a window and split it: the window, its active pane
    /// and the other one.
    fn agents_window(h: &mut Harness) -> (WindowId, PaneId, PaneId) {
        let (window, active) = h.agent_new_window(7);
        let other = h.agent_split(7, active.0);
        (window, active, other)
    }

    /// Lets agents move a window's focus to another pane.
    fn allow_pane_focus(h: &mut Harness) {
        h.state.config.policy =
            Policy::with_dangerous([CommandKind::SelectPane], InputMode::OwnPanes);
    }

    #[test]
    fn agent_zoom_pane_needs_every_pane_it_hides() {
        let (mut h, _rx) = Harness::viewing_agent_split();
        assert_agent_zooms(&mut h, W0, None, true);
        assert_eq!(h.window_of(0).active, P0);

        let out_of_a_persons = agent_zoom(&mut h, W0, None);
        assert_eq!(denied_kind(&out_of_a_persons), Some(CommandKind::ZoomPane));
        assert!(h.window_of(0).zoomed);
        assert_eq!(zoom(&mut h, W0).ok(), Some(zoomed(false)));

        h.human_selects(1);
        let hiding_a_persons = agent_zoom(&mut h, W0, None);
        assert_eq!(denied_kind(&hiding_a_persons), Some(CommandKind::ZoomPane));
        assert!(!h.window_of(0).zoomed);
        assert_eq!(h.window_of(0).active, P1);

        let (window, pane, _) = agents_window(&mut h);
        assert_agent_zooms(&mut h, window, None, true);
        assert_eq!(h.window_of(pane.0).active, pane);
        assert_agent_zooms(&mut h, window, None, false);
    }

    #[test]
    fn agent_zoom_of_a_one_pane_window_needs_its_pane() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let denied = agent_zoom(&mut h, W0, None);
        assert_eq!(denied_kind(&denied), Some(CommandKind::ZoomPane));
        let (window, _) = h.agent_new_window(7);
        assert_agent_zooms(&mut h, window, None, false);
    }

    #[test]
    fn agent_zoom_that_names_a_pane_needs_pane_focus() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let (window, active, other) = agents_window(&mut h);
        let denied = agent_zoom(&mut h, window, Some(other));
        assert_eq!(denied_kind(&denied), Some(CommandKind::SelectPane));
        assert_eq!(h.focus_of(active.0).0, active);
        allow_pane_focus(&mut h);
        assert_agent_zooms(&mut h, window, Some(other), true);
        assert_eq!(h.focus_of(active.0).0, other);
    }

    #[test]
    fn agent_zoom_that_names_a_pane_is_judged_by_the_panes_it_hides() {
        let (mut h, _rx) = Harness::viewing_agent_split();
        allow_pane_focus(&mut h);
        let over_a_persons = agent_zoom(&mut h, W0, Some(P1));
        assert_eq!(denied_kind(&over_a_persons), Some(CommandKind::ZoomPane));
        assert!(!h.window_of(0).zoomed);
    }

    const UNZOOM_DENIED: &str = "pane.zoom denied: this would unzoom a pane the agent did not create, which needs pane.zoom in [agents] allow";

    #[test]
    fn agent_changes_that_would_unzoom_a_persons_pane_need_zoom_pane() {
        let (mut h, _rx) = Harness::viewing_agent_split();
        assert_eq!(zoom(&mut h, W0).ok(), Some(zoomed(true)));
        let spawned = h.spawned.lock().unwrap().len();
        let changes = [
            split(1, Axis::TopBottom, false),
            Command::ResizePane {
                pane: P1,
                direction: Direction::Left,
                cells: 1,
            },
            Command::KillPane { pane: P1 },
            Command::BreakPane {
                pane: P1,
                to: None,
                focus: false,
            },
        ];
        for change in changes {
            let result = h.run(agent(7), change.clone());
            assert_eq!(denied_kind(&result), Some(CommandKind::ZoomPane));
            assert_eq!(result.unwrap_err().to_string(), UNZOOM_DENIED, "{change:?}");
            assert!(h.window_of(0).zoomed, "{change:?}");
            assert_eq!(h.window_of(0).layout.panes(), [P0, P1]);
            assert_eq!(h.spawned.lock().unwrap().len(), spawned);
        }
        h.state.config.policy =
            Policy::with_dangerous([CommandKind::ZoomPane], InputMode::OwnPanes);
        assert!(h.run(agent(7), Command::KillPane { pane: P1 }).is_ok());
        assert!(!h.window_of(0).zoomed);
    }

    #[test]
    fn agent_split_in_a_window_zoomed_on_its_own_pane_unzooms_it() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        assert_eq!(h.agent_split(7, 0), P1);
        h.human_selects(1);
        assert_eq!(zoom(&mut h, W0).ok(), Some(zoomed(true)));
        let result = h.run(agent(7), split(1, Axis::TopBottom, false));
        assert!(
            matches!(result, Ok(Outcome::PaneCreated { .. })),
            "{result:?}"
        );
        assert!(!h.window_of(0).zoomed);
    }
}
