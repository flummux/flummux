//! Typing into panes, splitting them, and closing them when they exit.

use tokio::sync::mpsc::error::TrySendError;

use super::{Start, State, move_focus};
use crate::command::{Actor, Axis, CommandError, Outcome};
use crate::layout::{LayoutError, Removal};
use crate::model::{PaneId, Window};
use crate::pty::PaneRequest;

impl State {
    pub(super) fn send_input(
        &mut self,
        pane: PaneId,
        bytes: Vec<u8>,
    ) -> Result<Outcome, CommandError> {
        let target = self
            .pane_mut(pane)
            .ok_or(CommandError::PaneNotFound(pane))?;
        match target.handle.tx.try_send(PaneRequest::Write(bytes)) {
            Ok(()) => Ok(Outcome::InputSent),
            Err(TrySendError::Full(_)) => Err(CommandError::PaneBusy(pane)),
            Err(TrySendError::Closed(_)) => Err(CommandError::PaneNotFound(pane)),
        }
    }

    pub(super) fn split_pane(
        &mut self,
        actor: &Actor,
        pane: PaneId,
        axis: Axis,
        start: Start,
        focus: bool,
    ) -> Result<Outcome, CommandError> {
        let loc = self.locate(pane).ok_or(CommandError::PaneNotFound(pane))?;
        let new = self.next_pane_id();
        let window = self.window(loc).ok_or(CommandError::PaneNotFound(pane))?;
        let mut layout = window.layout.clone();
        layout.split(pane, new, axis).map_err(|err| match err {
            LayoutError::TooSmall(id) => CommandError::PaneTooSmall(id),
            LayoutError::PaneNotFound(id) => CommandError::PaneNotFound(id),
        })?;
        let rect = layout.rect_of(new).ok_or(CommandError::PaneNotFound(new))?;
        let spawned = self.spawn_in(actor, loc.session, start, rect.size())?;
        let window = self
            .window_mut(loc)
            .ok_or(CommandError::PaneNotFound(pane))?;
        window.zoomed = false;
        window.layout = layout;
        window.panes.insert(new, spawned);
        if focus {
            set_active(window, new);
        }
        self.sync_panes(loc.session);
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
        let order = window.layout.panes();
        match window.layout.remove(pane) {
            Removal::Removed => {}
            Removal::Last => return self.remove_window(loc),
            Removal::NotFound => {
                tracing::warn!(%pane, "exited pane was not in its window's layout");
            }
        }
        window.panes.remove(&pane);
        window.zoomed = false;
        refocus(window, pane, &order);
        self.sync_panes(loc.session);
        self.mark_dirty(loc.session);
        false
    }
}

/// Gives `pane` focus in `window`, remembering the pane it moved from.
pub(super) fn set_active(window: &mut Window, pane: PaneId) {
    move_focus(&mut window.active, &mut window.last_active, pane);
}

/// Moves focus off `dead`, which was at its place in `order` (the
/// window's panes in tree order before it was removed): to the last active
/// pane, otherwise the pane before it, otherwise the pane after it.
fn refocus(window: &mut Window, dead: PaneId, order: &[PaneId]) {
    if window.last_active == Some(dead) {
        window.last_active = None;
    }
    if window.active != dead {
        return;
    }
    let at = order.iter().position(|id| *id == dead);
    let before = at.and_then(|i| i.checked_sub(1)).and_then(|i| order.get(i));
    let after = at.and_then(|i| order.get(i + 1));
    if let Some(next) = window
        .last_active
        .take()
        .or_else(|| before.or(after).copied())
    {
        window.active = next;
    }
}

#[cfg(test)]
mod tests {
    use flummux_protocol::{ServerMessage, Size};

    use super::super::harness::{
        CWD, Harness, P0, P1, P2, P3, agent, drain, human, new_window, split, type_into,
    };
    use super::*;
    use crate::command::{Command, CommandKind};
    use crate::model::{ClientId, WindowId};
    use crate::policy::{Denied, InputPolicy, Policy};
    use crate::pty::SpawnError;

    #[test]
    fn send_input_writes_to_pane() {
        let mut h = Harness::safe();
        h.create(None);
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

    fn denied_kind(result: &Result<Outcome, CommandError>) -> Option<CommandKind> {
        match result {
            Err(CommandError::Denied(Denied { kind, .. })) => Some(*kind),
            _ => None,
        }
    }

    #[test]
    fn agent_focus_moves_need_dangerous() {
        let (mut h, _rx) = Harness::viewing(16);
        let split_denied = h.run(agent(7), split(0, Axis::LeftRight, true));
        assert_eq!(denied_kind(&split_denied), Some(CommandKind::SelectPane));
        let window_denied = h.run(agent(7), new_window(0, true));
        assert_eq!(denied_kind(&window_denied), Some(CommandKind::SelectWindow));
        assert_eq!(h.spawned.lock().unwrap().len(), 1);
        let focus = h.state.focus(ClientId(1)).unwrap();
        assert_eq!((focus.window, focus.pane), (WindowId(0), P0));

        h.state.policy = Policy::with_dangerous(
            [CommandKind::SelectPane, CommandKind::SelectWindow],
            InputPolicy::OwnPanes,
        );
        h.run(agent(7), split(0, Axis::LeftRight, true)).unwrap();
        assert_eq!(h.state.focus(ClientId(1)).unwrap().pane, P1);
        let Ok(Outcome::WindowCreated { window, pane }) = h.run(agent(7), new_window(0, true))
        else {
            panic!("new-window under [dangerous] failed");
        };
        let focus = h.state.focus(ClientId(1)).unwrap();
        assert_eq!((focus.window, focus.pane), (window, pane));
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
}
