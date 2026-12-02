//! Opening windows, and closing them when their last pane exits.

use std::collections::BTreeSet;

use super::{PaneLoc, Start, State, move_focus};
use crate::command::{Actor, CommandError, Outcome};
use crate::model::{Session, SessionId, Window, WindowId};

impl State {
    pub(super) fn new_window(
        &mut self,
        actor: &Actor,
        session: SessionId,
        start: Start,
        focus: bool,
    ) -> Result<Outcome, CommandError> {
        let target = self.session(session)?;
        let index = lowest_free_index(target);
        let size = target.size;
        let pane = self.spawn_in(actor, session, start, size)?;
        let pane_id = pane.id;
        let window = self.take_window_id();
        let target = self.session_mut(session)?;
        target
            .windows
            .insert(window, Window::new(window, index, pane));
        if focus {
            select(target, window);
            target.dirty = true;
        }
        Ok(Outcome::WindowCreated {
            window,
            pane: pane_id,
        })
    }

    /// Removes the window at `loc`, whose last pane exited. If it was
    /// active, the session falls back to its last window, otherwise the
    /// nearest lower index, otherwise the nearest higher one; with no
    /// windows left the session ends. Returns whether it ended.
    pub(super) fn remove_window(&mut self, loc: PaneLoc) -> bool {
        let Some(session) = self.sessions.get_mut(&loc.session) else {
            tracing::warn!(session = %loc.session, "closing a window of a missing session");
            return false;
        };
        let Some(removed) = session.windows.remove(&loc.window) else {
            tracing::warn!(window = %loc.window, "closing a missing window");
            return false;
        };
        if session.windows.is_empty() {
            self.end_session(loc.session);
            return true;
        }
        if session.last_window == Some(removed.id) {
            session.last_window = None;
        }
        if session.active == removed.id {
            let next = session
                .last_window
                .take()
                .or_else(|| nearest_index(session, removed.index));
            if let Some(next) = next {
                session.active = next;
            }
        }
        session.dirty = true;
        false
    }
}

/// The smallest index no window of `session` has.
fn lowest_free_index(session: &Session) -> u32 {
    let used: BTreeSet<u32> = session.windows.values().map(|w| w.index).collect();
    let mut free = 0;
    while used.contains(&free) {
        free += 1;
    }
    free
}

/// The window with the nearest index below `index`, otherwise the nearest
/// above it.
fn nearest_index(session: &Session, index: u32) -> Option<WindowId> {
    let windows = || session.windows.values();
    windows()
        .filter(|w| w.index < index)
        .max_by_key(|w| w.index)
        .or_else(|| {
            windows()
                .filter(|w| w.index > index)
                .min_by_key(|w| w.index)
        })
        .map(|w| w.id)
}

/// Makes `window` the active window of `session`, remembering the one it
/// moved from.
pub(super) fn select(session: &mut Session, window: WindowId) {
    move_focus(&mut session.active, &mut session.last_window, window);
}

#[cfg(test)]
mod tests {
    use flummux_protocol::{DetachReason, ServerMessage, Size};
    use tokio::sync::mpsc;

    use super::super::harness::{CWD, Harness, P0, P1, P2, P3, agent, drain, human, new_window};
    use super::*;
    use crate::command::Command;
    use crate::pty::SpawnError;

    const W0: WindowId = WindowId(0);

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
        let detached = ServerMessage::Detached {
            reason: DetachReason::SessionExited,
        };
        assert!(drain(&mut rx).contains(&detached));
        assert!(h.state.sessions.is_empty());
        assert!(!h.state.pane_exited(P0));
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
}
