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
            self.relayout(session);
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
        self.relayout(loc.session);
        Ok(Outcome::PaneResized)
    }

    pub(super) fn zoom_pane(&mut self, window: WindowId) -> Result<Outcome, CommandError> {
        let (session, found) = self.window_by_id_mut(window)?;
        if found.panes.len() < 2 {
            return Ok(Outcome::ZoomToggled { zoomed: false });
        }
        found.zoomed = !found.zoomed;
        let zoomed = found.zoomed;
        self.relayout(session);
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
        PaneTarget::Last => window.last_active.ok_or(CommandError::NoLastPane),
    }
}

#[cfg(test)]
mod tests {
    use flummux_protocol::{ServerMessage, Size};
    use tokio::sync::mpsc;

    use super::super::harness::{
        Command, Harness, INPUT_BACKLOG, P0, P1, P2, PaneRequest, agent, human,
    };
    use super::*;
    use crate::command::{Axis, WindowTarget};
    use crate::model::SessionId;

    const W0: WindowId = WindowId(0);
    const NOTHING: [PaneRequest; 0] = [];

    /// Panes `%0` (left), `%1` (top right) and `%2` (bottom right) in
    /// window `@0`, with `%0` active and every request so far drained.
    fn three() -> (Harness, mpsc::Receiver<ServerMessage>) {
        let (h, rx) =
            Harness::viewing_split(&[(0, Axis::LeftRight, false), (1, Axis::TopBottom, false)]);
        for pane in 0..3 {
            h.requests(pane);
        }
        (h, rx)
    }

    /// `%0` and `%1` side by side in the active window `@0`, and `%2` alone
    /// in window `@1`, with `%0` active.
    fn two_windows() -> (Harness, mpsc::Receiver<ServerMessage>) {
        let (mut h, rx) = Harness::viewing_split(&[(0, Axis::LeftRight, false)]);
        h.new_window(0, false);
        (h, rx)
    }

    /// `%0` and the active `%1` side by side in window `@0`, with every
    /// request so far drained and no frame owed.
    fn pair() -> (Harness, mpsc::Receiver<ServerMessage>) {
        let (mut h, rx) = Harness::viewing_split(&[(0, Axis::LeftRight, true)]);
        h.requests(0);
        h.requests(1);
        h.state.render_dirty();
        (h, rx)
    }

    /// [`pair`], zoomed.
    fn zoomed_pair() -> (Harness, mpsc::Receiver<ServerMessage>) {
        let (mut h, rx) = pair();
        assert_eq!(zoom(&mut h, W0).ok(), Some(zoomed(true)));
        h.requests(1);
        h.state.render_dirty();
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
        h.run(human(1), Command::ZoomPane { window })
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
        let (mut h, _rx) = Harness::viewing_split(&[(0, Axis::LeftRight, false)]);
        h.requests(0);
        h.requests(1);
        h.state.render_dirty();
        assert_eq!(widen(&mut h, 0, 5).ok(), Some(Outcome::PaneResized));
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
        assert_eq!(h.requests(1), NOTHING);
        assert_eq!(widen(&mut h, 1, 5).ok(), Some(Outcome::PaneResized));
        assert_eq!(h.requests(0), resized(45, 24));
        assert_unzoomed(&h, 34, 24);
    }

    #[test]
    fn zoom_resizes_active_pane_to_window_and_back() {
        let (mut h, _rx) = pair();
        assert_eq!(zoom(&mut h, W0).ok(), Some(zoomed(true)));
        assert!(h.window_of(0).zoomed);
        assert!(h.session(0).dirty);
        assert_eq!(h.requests(1), resized(80, 24));
        assert_eq!(h.requests(0), NOTHING);
        let view = h.state.view(SessionId(0)).unwrap();
        assert_eq!((view.panes.len(), view.separators.len()), (1, 0));
        assert_eq!(zoom(&mut h, W0).ok(), Some(zoomed(false)));
        assert!(!h.window_of(0).zoomed);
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
            assert!(!h.window_of(0).zoomed);
        }
        assert!(!h.session(0).dirty);
        assert_eq!(h.requests(0), NOTHING);
    }

    #[test]
    fn split_and_select_unzoom_first() {
        let (mut h, _rx) = zoomed_pair();
        h.split(1, Axis::TopBottom, false);
        assert_eq!(h.requests(0), NOTHING);
        assert_unzoomed(&h, 39, 12);

        let (mut h, _rx) = zoomed_pair();
        h.assert_selects(&[to(PaneTarget::Next, P0)]);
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
        assert_eq!(h.requests(1), NOTHING);
    }

    #[test]
    fn exiting_zoomed_pane_unzooms() {
        let (mut h, _rx) = zoomed_pair();
        assert!(!h.state.pane_exited(P1));
        assert!(!h.window_of(0).zoomed);
        assert_eq!(h.requests(0), resized(80, 24));

        let (mut h, _rx) =
            Harness::viewing_split(&[(0, Axis::LeftRight, true), (1, Axis::TopBottom, true)]);
        assert_eq!(zoom(&mut h, W0).ok(), Some(zoomed(true)));
        h.requests(1);
        assert!(!h.state.pane_exited(P2));
        assert_eq!(h.focus_of(0), (P1, None));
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

    #[test]
    fn agent_resize_and_zoom_pane_allowed_in_safe_mode() {
        let (mut h, _rx) = pair();
        let resize = Command::ResizePane {
            pane: P0,
            direction: Direction::Left,
            cells: 2,
        };
        assert_eq!(h.run(agent(7), resize).ok(), Some(Outcome::PaneResized));
        assert_eq!(h.pane(0).size, Size::new(38, 24));
        let zoom = Command::ZoomPane { window: W0 };
        assert_eq!(h.run(agent(7), zoom).ok(), Some(zoomed(true)));
        assert_eq!(h.pane(1).size, Size::new(80, 24));
    }
}
