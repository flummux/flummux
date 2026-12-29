//! Opening windows, breaking panes out into them, and closing them when
//! their last pane exits or they are killed.

use std::collections::BTreeSet;

use super::join::take_out;
use super::spawn::Launch;
use super::{PaneLoc, State, leave_focus, move_focus};
use crate::command::{Actor, Command, CommandError, Outcome, WindowTarget};
use crate::layout::cycle;
use crate::model::{PaneId, Session, SessionId, Window, WindowId};

impl State {
    /// Runs a [`Command::NewWindow`] of `session`, which `State::execute`
    /// sends here. Its index is checked before anything is started. Any other
    /// command opens nothing and fails as [`CommandError::UnknownSession`].
    pub(super) fn new_window(
        &mut self,
        actor: &Actor,
        session: SessionId,
        cmd: Command,
    ) -> Result<Outcome, CommandError> {
        let Command::NewWindow {
            index,
            command,
            cwd,
            focus,
            ..
        } = cmd
        else {
            return Err(CommandError::UnknownSession(session));
        };
        let target = self.session(session)?;
        let index = match index {
            Some(index) if target.windows.values().any(|w| w.index == index) => {
                return Err(CommandError::WindowIndexInUse(index));
            }
            Some(index) => index,
            None => lowest_free_index(target, self.config.windows.base_index)
                .ok_or(CommandError::NoFreeWindowIndex)?,
        };
        let size = target.size;
        let pane = self.spawn_in(actor, session, Launch { command, cwd }, size)?;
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

    /// Moves `pane` into a new window of the session `to`, or of its own. A
    /// window's only pane takes its window along instead. Every check is made
    /// before anything changes.
    pub(super) fn break_pane(
        &mut self,
        pane: PaneId,
        to: Option<SessionId>,
        focus: bool,
    ) -> Result<Outcome, CommandError> {
        let Breakout {
            from,
            alone,
            to,
            index,
        } = self.breakout(pane, to)?;
        if alone && to == from.session {
            self.reindex(from, index, focus)?;
            let window = from.window;
            return Ok(Outcome::PaneBroken { window, pane });
        }
        let size = self.session(to)?.size;
        let mut broken = if alone {
            self.take_window(from)
                .map(|(window, _)| window)
                .ok_or(CommandError::WindowNotFound(from.window))?
        } else {
            let old = self
                .window_mut(from)
                .ok_or(CommandError::PaneNotFound(pane))?;
            let (taken, _) = take_out(old, pane)?;
            Window::new(self.take_window_id(), index, taken)
        };
        broken.index = index;
        broken.layout.set_size(size);
        let window = broken.id;
        let session = self.session_mut(to)?;
        session.windows.insert(window, broken);
        if focus {
            select(session, window);
        }
        self.mark_dirty(from.session);
        self.mark_dirty(to);
        Ok(Outcome::PaneBroken { window, pane })
    }

    /// What breaking `pane` out into the session `to`, or its own, does.
    ///
    /// # Errors
    ///
    /// The error of a pane, a session or a free index that does not exist.
    fn breakout(&self, pane: PaneId, to: Option<SessionId>) -> Result<Breakout, CommandError> {
        let (from, count) = self.laid_out(pane)?;
        let alone = count < 2;
        let to = to.unwrap_or(from.session);
        let index = lowest_free_index(self.session(to)?, self.config.windows.base_index)
            .ok_or(CommandError::NoFreeWindowIndex)?;
        Ok(Breakout {
            from,
            alone,
            to,
            index,
        })
    }

    /// Gives the window at `loc` the free index `index` of its session, and
    /// shows it if `focus`. Otherwise the window shown gives way
    /// ([`give_way`]), and any other keeps its place in the history.
    fn reindex(&mut self, loc: PaneLoc, index: u32, focus: bool) -> Result<(), CommandError> {
        let session = self.session_mut(loc.session)?;
        let window = session
            .windows
            .get_mut(&loc.window)
            .ok_or(CommandError::WindowNotFound(loc.window))?;
        let old = std::mem::replace(&mut window.index, index);
        if focus {
            select(session, loc.window);
        } else if session.active == loc.window {
            give_way(session, loc.window, old);
        }
        session.dirty = true;
        Ok(())
    }

    pub(super) fn select_window(
        &mut self,
        session: SessionId,
        target: WindowTarget,
    ) -> Result<Outcome, CommandError> {
        let found = self.session_mut(session)?;
        let window = resolve_window(found, target)?;
        if window != found.active {
            select(found, window);
            found.dirty = true;
        }
        Ok(Outcome::WindowSelected { window })
    }

    /// Removes the window at `loc`, whose last pane exited or which was
    /// killed, dropping its panes, as [`State::take_window`] takes it out.
    /// With `renumber-windows` the rest are then renumbered from
    /// `base-index`. Returns whether the session ended.
    pub(super) fn remove_window(&mut self, loc: PaneLoc) -> bool {
        let Some((_, ended)) = self.take_window(loc) else {
            return false;
        };
        let options = self.config.windows;
        if options.renumber
            && let Some(session) = self.sessions.get_mut(&loc.session)
        {
            renumber(session, options.base_index);
        }
        ended
    }

    /// Takes the window at `loc` out of its session, leaving the indices of
    /// the rest as they are. If it was active, the session shows what
    /// [`give_way`] picks; with no windows left the session ends. Returns the
    /// window and whether the session ended, or `None` if there is no such
    /// window.
    fn take_window(&mut self, loc: PaneLoc) -> Option<(Window, bool)> {
        let Some(session) = self.sessions.get_mut(&loc.session) else {
            tracing::warn!(session = %loc.session, "closing a window of a missing session");
            return None;
        };
        let Some(removed) = session.windows.remove(&loc.window) else {
            tracing::warn!(window = %loc.window, "closing a missing window");
            return None;
        };
        if session.windows.is_empty() {
            self.end_session(loc.session);
            return Some((removed, true));
        }
        give_way(session, removed.id, removed.index);
        session.dirty = true;
        Some((removed, false))
    }
}

/// Forgets `window`, which leaves the index `old` or has closed. If it was
/// shown, the one used before it is, or with none the nearest below `old`,
/// else the highest, which may be `window` itself, as in tmux.
fn give_way(session: &mut Session, window: WindowId, old: u32) {
    let nearest = session
        .windows
        .values()
        .max_by_key(|w| (w.index < old, w.index))
        .map(|w| w.id);
    leave_focus(
        &mut session.active,
        &mut session.last_windows,
        window,
        nearest,
    );
}

/// What a `break-pane` moves and where, once every check has passed.
struct Breakout {
    /// Where the pane is.
    from: PaneLoc,
    /// Whether the pane is its window's only one, so that the window moves.
    alone: bool,
    /// The session the window ends up in.
    to: SessionId,
    /// The index the window takes there.
    index: u32,
}

/// Gives the windows of `session` consecutive indices from `base`, keeping
/// their index order, as tmux's `session_renumber_windows` does. Indices
/// wrap from `u32::MAX` to 0, as [`lowest_free_index`] does.
fn renumber(session: &mut Session, base: u32) {
    let mut order: Vec<(u32, WindowId)> =
        session.windows.values().map(|w| (w.index, w.id)).collect();
    order.sort_unstable();
    for (offset, (_, id)) in (0u32..).zip(order) {
        if let Some(window) = session.windows.get_mut(&id) {
            window.index = base.wrapping_add(offset);
        }
    }
}

/// The first index from `base` up to `u32::MAX`, then from 0 to just below
/// `base`, that no window of `session` has, as tmux's `winlink_next_index`
/// wraps.
/// `None` when every index is taken.
fn lowest_free_index(session: &Session, base: u32) -> Option<u32> {
    let used: BTreeSet<u32> = session.windows.values().map(|w| w.index).collect();
    (base..=u32::MAX)
        .chain(0..base)
        .find(|index| !used.contains(index))
}

/// The window of `session` that `target` names. Stepping through a
/// one-window session stays on its window.
fn resolve_window(session: &Session, target: WindowTarget) -> Result<WindowId, CommandError> {
    let step = |forward| {
        let mut windows: Vec<&Window> = session.windows.values().collect();
        windows.sort_by_key(|window| window.index);
        let order: Vec<WindowId> = windows.iter().map(|window| window.id).collect();
        cycle(&order, session.active, forward).unwrap_or(session.active)
    };
    match target {
        WindowTarget::Id(id) if session.windows.contains_key(&id) => Ok(id),
        WindowTarget::Id(id) => Err(CommandError::WindowNotFound(id)),
        WindowTarget::Index(index) => session
            .windows
            .values()
            .find(|window| window.index == index)
            .map(|window| window.id)
            .ok_or(CommandError::WindowIndexNotFound(index)),
        WindowTarget::Next => Ok(step(true)),
        WindowTarget::Previous => Ok(step(false)),
        WindowTarget::Last => session
            .last_windows
            .previous()
            .ok_or(CommandError::NoLastWindow),
    }
}

/// Makes `window` the active window of `session`, remembering the one it
/// moved from.
pub(super) fn select(session: &mut Session, window: WindowId) {
    move_focus(&mut session.active, &mut session.last_windows, window);
}

#[cfg(test)]
mod tests {
    use crate::outbox::OutboxReceiver;
    use flummux_config::InputMode;
    use flummux_protocol::Size;

    use super::super::harness::{
        CWD, Command, Harness, INPUT_BACKLOG, P0, P1, P2, P3, PaneRequest, Policy, SpawnError,
        agent, assert_session_ended, denied_kind, emptied_a_session, human, new_window,
    };
    use super::*;
    use crate::command::{Axis, CommandKind};
    use crate::policy::Denied;
    use crate::start_dir::StartDir;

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
    fn gapped() -> (Harness, OutboxReceiver) {
        let (mut h, rx) = with_a_gap();
        let (window, pane) = h.new_window(0, false);
        assert_eq!((window, pane), (WindowId(3), P3));
        assert_eq!(h.window_of(3).index, 1);
        assert_eq!(h.session(0).last_windows.previous(), None);
        (h, rx)
    }

    /// Session `$0` with windows at indices 0 and 2: index 1's window
    /// closed when its pane exited.
    fn with_a_gap() -> (Harness, OutboxReceiver) {
        let (mut h, rx) = Harness::viewing(INPUT_BACKLOG);
        h.new_window(0, false);
        h.new_window(0, false);
        h.state.pane_exited(P1);
        (h, rx)
    }

    #[test]
    fn the_index_after_the_last_wraps_to_the_lowest_free_one() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let only = session_mut(&mut h).windows.get_mut(&W0).unwrap();
        only.index = u32::MAX;
        assert_eq!(lowest_free_index(h.session(0), u32::MAX), Some(0));
        h.new_window(0, false);
        assert_eq!(h.window_of(1).index, 0);
        assert_eq!(lowest_free_index(h.session(0), u32::MAX), Some(1));
    }

    #[test]
    fn new_window_takes_lowest_free_index_and_becomes_active() {
        let (mut h, _rx) = with_a_gap();
        let (window, pane) = h.new_window(0, true);
        assert_eq!(h.window_of(pane.0).index, 1);
        let session = h.session(0);
        assert_eq!(
            (session.active, session.last_windows.previous()),
            (window, Some(W0))
        );
        assert!(session.dirty);
        let (id, spec, size) = h.last_spawn();
        assert_eq!(id, pane);
        assert_eq!(spec.cwd, StartDir::Remembered(Some(CWD.into())));
        assert_eq!(size, Size::new(80, 24));
    }

    #[test]
    fn new_window_without_focus_keeps_the_current_window() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let (window, pane) = h.new_window(0, false);
        assert_eq!((window, pane), (WindowId(1), P1));
        assert_eq!(h.window_of(1).index, 1);
        let session = h.session(0);
        assert_eq!(
            (session.active, session.last_windows.previous()),
            (W0, None)
        );
        assert_eq!(session.windows.len(), 2);
    }

    #[test]
    fn new_window_for_unknown_session_errors() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        assert!(matches!(
            h.run(human(1), new_window(9, true)),
            Err(CommandError::UnknownSession(SessionId(9)))
        ));
        assert_eq!(h.spawned.lock().unwrap().len(), 1);
    }

    #[test]
    fn failed_new_window_adds_nothing() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let cmd = Command::NewWindow {
            session: SessionId(0),
            index: None,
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
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let cmd = Command::NewWindow {
            session: SessionId(0),
            index: None,
            command: None,
            cwd: Some("/elsewhere".into()),
            focus: false,
        };
        h.run(human(1), cmd).unwrap();
        let (_, spec, _) = h.last_spawn();
        assert_eq!(spec.cwd, StartDir::Named("/elsewhere".into()));
    }

    #[test]
    fn a_window_asked_for_at_an_index_gets_it_unless_it_is_taken() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let mut open_at = |index| {
            let cmd = Command::NewWindow {
                session: SessionId(0),
                index,
                command: None,
                cwd: None,
                focus: false,
            };
            let opened = h.run(human(1), cmd);
            opened.err().map(|error| error.to_string())
        };
        let in_use = |index| Some(format!("create window failed: index {index} in use"));
        assert_eq!(open_at(Some(5)), None);
        assert_eq!(open_at(Some(5)), in_use(5));
        assert_eq!(open_at(Some(0)), in_use(0));
        assert_eq!(open_at(None), None);
        let mut taken: Vec<u32> = h.session(0).windows.values().map(|w| w.index).collect();
        taken.sort_unstable();
        assert_eq!(taken, [0, 1, 5]);
    }

    #[test]
    fn agent_new_window_without_focus_allowed_in_safe_mode() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let outcome = h.run(agent(7), new_window(0, false));
        assert!(matches!(outcome, Ok(Outcome::WindowCreated { .. })));
        h.assert_agent_owns(7, 1);
    }

    #[test]
    fn exiting_last_pane_of_active_window_selects_last_window() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.new_window(0, false);
        h.new_window(0, true);
        assert_eq!(h.session(0).last_windows.previous(), Some(W0));
        assert_eq!(h.active_after_exit(P2), W0);
        assert_eq!(h.session(0).last_windows.previous(), None);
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
    fn without_a_lower_index_the_highest_one_is_selected_however_the_window_closes() {
        let closings: [fn(&mut Harness); 3] = [
            |h| assert!(!h.state.pane_exited(P0)),
            |h| assert!(h.run(human(1), kill(0)).is_ok()),
            |h| {
                let killed = h.run(human(1), Command::KillWindow { window: W0 });
                assert_eq!(killed.ok(), Some(Outcome::WindowKilled));
            },
        ];
        for close in closings {
            let (mut h, _rx) = gapped();
            close(&mut h);
            assert_eq!(h.window_focus(0), (W2, None));
        }
    }

    #[test]
    fn renumbering_after_the_lowest_window_closes_shows_the_highest() {
        let mut h = three_from_one(|o| o.renumber_windows = true);
        assert_eq!(h.active_after_exit(P0), W2);
        assert_eq!(indices(&h), [(W1, 1), (W2, 2)]);
    }

    #[test]
    fn closing_an_inactive_window_keeps_the_active_one() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let (window, _) = h.new_window(0, true);
        assert_eq!(h.active_after_exit(P0), window);
        assert_eq!(h.session(0).last_windows.previous(), None);
    }

    #[test]
    fn exiting_last_pane_of_last_window_ends_session() {
        let (mut h, mut rx) = Harness::viewing(INPUT_BACKLOG);
        h.new_window(0, true);
        assert!(!h.state.pane_exited(P1));
        assert!(h.state.pane_exited(P0));
        assert_session_ended(&h, &mut rx);
        assert!(!h.state.pane_exited(P0));
    }

    #[test]
    fn select_remembers_the_previous_window_only_when_focus_moves() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let (window, _) = h.new_window(0, false);
        let session = session_mut(&mut h);
        select(session, W0);
        assert_eq!(session.last_windows.previous(), None);
        select(session, window);
        assert_eq!(
            (session.active, session.last_windows.previous()),
            (window, Some(W0))
        );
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
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.new_window(0, false);
        h.new_window(0, true);
        session_mut(&mut h).dirty = false;
        h.assert_selects(&[to(WindowTarget::Next, W0)]);
        assert_eq!(h.session(0).last_windows.previous(), Some(W2));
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
        assert_eq!(h.session(0).last_windows.previous(), Some(W2));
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
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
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
        assert_eq!(
            (session.active, session.last_windows.previous()),
            (W0, None)
        );
    }

    #[test]
    fn select_window_by_id_needs_the_window_in_the_session() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let (window, _) = h.new_window(0, false);
        h.assert_selects(&[to(WindowTarget::Id(window), window)]);
        h.create(Some("other"));
        let elsewhere = h.session(1).active;
        let error = h
            .run(human(1), select_in_session(WindowTarget::Id(elsewhere)))
            .unwrap_err();
        assert_eq!(error.to_string(), format!("can't find window: {elsewhere}"));
        assert_eq!(h.session(0).active, window);
    }

    #[test]
    fn selecting_the_active_window_changes_nothing() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.assert_selects(&[to(WindowTarget::Next, W0), to(WindowTarget::Previous, W0)]);
        h.new_window(0, true);
        session_mut(&mut h).dirty = false;
        h.assert_selects(&[to(WindowTarget::Index(1), W1)]);
        let session = h.session(0);
        assert_eq!(session.last_windows.previous(), Some(W0));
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

    /// Session `$0` with windows `@0`, `@1` and `@2` numbered from 1 under
    /// `edit`.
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
        assert_eq!(h.session(0).last_windows.previous(), Some(WindowId(2)));
        h.run(human(0), select_in_session(WindowTarget::Last))
            .unwrap();
        assert_eq!(h.session(0).active, WindowId(2));
    }

    #[test]
    fn closing_the_active_window_leaves_the_one_used_before_it_as_last() {
        let (mut h, _rx) = Harness::viewing_three_windows();
        h.run(human(1), Command::KillWindow { window: W2 }).unwrap();
        assert_eq!(h.window_focus(0), (W1, Some(W0)));
        h.assert_selects(&[to(WindowTarget::Last, W0), to(WindowTarget::Last, W1)]);
    }

    #[test]
    fn closing_window_after_window_goes_back_by_use_not_by_index() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        for _ in 0..3 {
            h.new_window(0, false);
        }
        h.assert_selects(&[W3, W1, W2].map(|window| to(WindowTarget::Id(window), window)));
        assert_eq!(h.active_after_exit(P2), W1);
        assert_eq!(h.window_focus(0), (W1, Some(W3)));
        assert_eq!(h.active_after_exit(P1), W3);
        assert_eq!(h.active_after_exit(P3), W0);
        assert_eq!(h.window_focus(0), (W0, None));
    }

    #[test]
    fn closing_the_last_window_makes_the_one_used_before_it_the_last() {
        let (mut h, _rx) = Harness::viewing_three_windows();
        assert_eq!(h.active_after_exit(P1), W2);
        assert_eq!(h.window_focus(0), (W2, Some(W0)));
    }

    #[test]
    fn a_window_used_twice_is_remembered_once() {
        let (mut h, _rx) = Harness::viewing_three_windows();
        let last = WindowTarget::Last;
        h.assert_selects(&[to(last, W1), to(last, W2), to(last, W1), to(last, W2)]);
        assert_eq!(h.active_after_exit(P1), W2);
        assert_eq!(h.window_focus(0), (W2, Some(W0)));
        assert_eq!(h.active_after_exit(P2), W0);
        assert_eq!(h.window_focus(0), (W0, None));
    }

    #[test]
    fn renumbering_keeps_the_older_windows() {
        let mut h = three_from_one(|o| o.renumber_windows = true);
        for index in [3, 2] {
            h.run(human(0), select_in_session(WindowTarget::Index(index)))
                .unwrap();
        }
        h.state.pane_exited(P1);
        assert_eq!(indices(&h), [(W0, 1), (W2, 2)]);
        assert_eq!(h.window_focus(0), (W2, Some(W0)));
    }

    #[test]
    fn renumbering_wraps_past_the_top_of_the_range_in_order() {
        let mut h = Harness::with_options(|o| o.renumber_windows = true);
        h.state.config.windows.base_index = u32::MAX;
        h.create(None);
        h.new_window(0, false);
        h.new_window(0, false);
        assert_eq!(indices(&h), [(W1, 0), (WindowId(2), 1), (W0, u32::MAX)]);
        h.state.pane_exited(P0);
        assert_eq!(indices(&h), [(WindowId(2), 0), (W1, u32::MAX)]);
    }

    #[test]
    fn renumbering_after_a_base_index_change_keeps_index_order() {
        let mut h = Harness::with_options(|o| o.renumber_windows = true);
        h.create(None);
        h.new_window(0, false);
        let (_, last) = h.new_window(0, false);
        h.state.config.windows.base_index = 1;
        h.state.pane_exited(last);
        assert_eq!(indices(&h), [(W0, 1), (W1, 2)]);
    }

    fn kill(pane: u32) -> Command {
        Command::KillPane { pane: PaneId(pane) }
    }

    fn break_pane(pane: u32, focus: bool) -> Command {
        Command::BreakPane {
            pane: PaneId(pane),
            to: None,
            focus,
        }
    }

    /// The two ways to break `%pane` out within session `$0`: without a
    /// target session, and naming its own.
    const WITHIN: [fn(u32, bool) -> Command; 2] =
        [break_pane, |pane, focus| break_into(pane, 0, focus)];

    /// `break-pane -s` of `%pane`, run in session `$session`.
    fn break_into(pane: u32, session: u32, focus: bool) -> Command {
        Command::BreakPane {
            pane: PaneId(pane),
            to: Some(SessionId(session)),
            focus,
        }
    }

    /// Opens a window in `$0` running `argv` as client 1's human, expecting
    /// success, and returns its pane.
    fn open_running(h: &mut Harness, argv: &[&str]) -> PaneId {
        let cmd = Command::NewWindow {
            session: SessionId(0),
            index: None,
            command: Some(argv.iter().map(|&word| word.to_owned()).collect()),
            cwd: None,
            focus: false,
        };
        match h.run(human(1), cmd) {
            Ok(Outcome::WindowCreated { pane, .. }) => pane,
            other => panic!("new-window failed: {other:?}"),
        }
    }

    fn window_name(h: &Harness, pane: u32) -> &str {
        &h.window_of(pane).name
    }

    #[test]
    fn a_window_is_named_after_its_first_panes_program() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        assert_eq!(window_name(&h, 0), "sh");
        let pane = open_running(&mut h, &["/usr/local/bin/htop", "-d"]);
        assert_eq!(window_name(&h, pane.0), "htop");
        h.split(pane.0, Axis::LeftRight, false);
        assert_eq!(window_name(&h, pane.0), "htop");
    }

    #[test]
    fn a_broken_out_pane_names_its_window_after_its_program() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let pane = open_running(&mut h, &["top"]);
        h.split(pane.0, Axis::LeftRight, false);
        let Ok(Outcome::PaneBroken { window, .. }) = h.run(human(1), break_pane(pane.0, false))
        else {
            panic!("break-pane failed");
        };
        assert_eq!(h.session(0).windows[&window].name, "top");
    }

    #[test]
    fn a_program_with_an_empty_name_gives_its_window_a_name_anyway() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let pane = open_running(&mut h, &[""]);
        assert_eq!(window_name(&h, pane.0), "unnamed");
    }

    #[test]
    fn a_window_name_keeps_only_visible_characters() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let pane = open_running(&mut h, &["/x/a\u{1b}[31m\u{202e}b"]);
        assert_eq!(window_name(&h, pane.0), "a\u{FFFD}[31m\u{FFFD}b");
    }

    #[test]
    fn kill_last_pane_closes_window() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let (window, pane) = h.new_window(0, true);
        assert_eq!(pane, P1);
        assert!(matches!(h.run(human(1), kill(1)), Ok(Outcome::PaneKilled)));
        assert!(!h.session(0).windows.contains_key(&window));
        assert_eq!(h.session(0).active, W0);
    }

    #[test]
    fn kill_last_pane_of_session_ends_it() {
        let (mut h, mut rx) = Harness::viewing(INPUT_BACKLOG);
        h.run(human(1), kill(0)).unwrap();
        assert_session_ended(&h, &mut rx);
    }

    /// Two split panes in window `@0`, with `%1` broken out as a human.
    fn broken_second_pane(focus: bool) -> (Harness, OutboxReceiver) {
        let (mut h, rx) = Harness::viewing_split(&[(0, Axis::LeftRight, true)]);
        h.requests(0);
        let outcome = h.run(human(1), break_pane(1, focus));
        assert!(matches!(
            outcome,
            Ok(Outcome::PaneBroken {
                window: W1,
                pane: P1
            })
        ));
        (h, rx)
    }

    #[test]
    fn break_pane_moves_it_to_new_window_and_focuses() {
        let (mut h, _rx) = broken_second_pane(true);
        let session = h.session(0);
        assert_eq!(
            (session.active, session.last_windows.previous()),
            (W1, Some(W0))
        );
        assert_eq!(session.windows[&W1].index, 1);
        assert_eq!(h.window_of(1).layout.panes(), [P1]);
        assert_eq!(h.window_of(0).layout.panes(), [P0]);
        assert_eq!(h.focus_of(0), (P0, None));
        h.settle();
        assert_eq!(h.pane(1).size, Size::new(80, 24));
        assert_eq!(h.requests(1), [PaneRequest::Resize(Size::new(80, 24))]);
        assert_eq!(h.requests(0), []);
        assert_eq!(h.pane(0).size, Size::new(40, 24));
        h.run(
            human(1),
            Command::SelectWindow {
                session: SessionId(0),
                target: WindowTarget::Index(0),
            },
        )
        .unwrap();
        h.settle();
        assert_eq!(h.requests(0), [PaneRequest::Resize(Size::new(80, 24))]);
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
    fn breaking_out_the_active_pane_leaves_the_older_one_as_last() {
        let (mut h, _rx) = Harness::viewing_three_panes();
        h.run(human(1), break_pane(2, true)).unwrap();
        assert_eq!(h.focus_of(0), (P1, Some(P0)));
        assert_eq!(h.window_focus(0), (W1, Some(W0)));
    }

    #[test]
    fn break_pane_d_keeps_focus() {
        let (h, _rx) = broken_second_pane(false);
        let session = h.session(0);
        assert_eq!(
            (session.active, session.last_windows.previous()),
            (W0, None)
        );
        assert_eq!(h.window_of(1).layout.panes(), [P1]);
    }

    #[test]
    fn breaking_a_missing_pane_is_an_error() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.assert_pane_not_found(human(1), break_pane(9, true), PaneId(9));
    }

    #[test]
    fn a_pane_breaks_into_a_window_of_another_session() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.create(Some("b"));
        h.split(1, Axis::LeftRight, false);
        let Ok(Outcome::PaneBroken { window, pane: P2 }) = h.run(human(1), break_into(2, 0, true))
        else {
            panic!("break-pane failed");
        };
        assert_eq!(h.session(0).active, window);
        assert_eq!(h.window_of(1).layout.panes(), [P1]);
        assert_eq!(h.window_of(2).layout.rect_of(P2).unwrap().cols, 80);
    }

    #[test]
    fn a_windows_only_pane_takes_its_window_to_the_other_session() {
        let mut h = Harness::with_options(|o| o.renumber_windows = true);
        h.create(Some("a"));
        h.create(Some("b"));
        let (moved, pane) = h.new_window(1, true);
        let (after, _) = h.new_window(1, false);
        let rename = Command::RenameWindow {
            window: moved,
            name: "kept".into(),
        };
        h.run(human(1), rename).unwrap();
        let outcome = h.run(human(1), break_into(pane.0, 0, false));
        assert_eq!(
            outcome.ok(),
            Some(Outcome::PaneBroken {
                window: moved,
                pane
            })
        );
        let window = h.window_of(pane.0);
        assert_eq!((window.id, window.index, &*window.name), (moved, 1, "kept"));
        assert!(!window.automatic);
        assert_eq!(h.session(0).active, W0);
        let left = &h.session(1).windows;
        assert!(!left.contains_key(&moved));
        assert_eq!(
            left[&after].index, 2,
            "a window that moves away closes nothing"
        );
    }

    #[test]
    fn a_windows_only_pane_takes_its_window_to_a_free_index_of_its_own_session() {
        for within in WITHIN {
            let mut h = Harness::with_options(|o| o.renumber_windows = true);
            h.create(None);
            h.new_window(0, false);
            h.new_window(0, false);
            for (pane, focus, order, shown) in [
                (1, true, [(W0, 0), (W2, 2), (W1, 3)], (W1, Some(W0))),
                (1, false, [(W0, 0), (W1, 1), (W2, 2)], (W0, None)),
                (0, false, [(W1, 1), (W2, 2), (W0, 3)], (W0, None)),
            ] {
                let outcome = h.run(human(1), within(pane, focus));
                let (window, pane) = (WindowId(pane), PaneId(pane));
                assert_eq!(outcome.ok(), Some(Outcome::PaneBroken { window, pane }));
                assert_eq!(indices(&h), order);
                assert_eq!(h.window_focus(0), shown);
            }
        }
    }

    #[test]
    fn a_sessions_only_window_moves_to_a_free_index() {
        for within in WITHIN {
            let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
            for (focus, index) in [(true, 1), (false, 0)] {
                h.run(human(1), within(0, focus)).unwrap();
                assert_eq!(indices(&h), [(W0, index)]);
                assert_eq!(h.window_focus(0), (W0, None));
            }
        }
    }

    #[test]
    fn a_session_whose_shown_window_moves_away_shows_the_highest_index_left() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.create(Some("b"));
        h.new_window(1, false);
        h.new_window(1, false);
        h.run(human(1), break_into(1, 0, false)).unwrap();
        assert_eq!(h.window_focus(1), (W3, None));
    }

    #[test]
    fn a_shown_window_that_moves_gives_way_to_the_nearest_lower_index() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.new_window(0, false);
        h.new_window(0, false);
        h.run(human(1), break_into(0, 0, true)).unwrap();
        h.new_window(0, false);
        h.new_window(0, false);
        assert_eq!(
            indices(&h),
            [(W3, 0), (W1, 1), (W2, 2), (W0, 3), (WindowId(4), 4)]
        );
        assert_eq!(h.window_focus(0), (W0, None));
        h.run(human(1), break_into(0, 0, false)).unwrap();
        assert_eq!(h.window_focus(0), (W2, None));
    }

    #[test]
    fn a_window_not_shown_that_moves_within_its_session_keeps_its_place_in_the_history() {
        for (pane, focus) in [
            (0, (W2, Some(W1))),
            (1, (W2, Some(W1))),
            (2, (W1, Some(W0))),
        ] {
            let (mut h, _rx) = Harness::viewing_three_windows();
            h.run(human(1), break_into(pane, 0, false)).unwrap();
            assert_eq!(h.window_of(pane).index, 3);
            assert_eq!(h.window_focus(0), focus, "%{pane}");
        }
    }

    #[test]
    fn last_window_finds_the_only_window_used_before_after_it_moved() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.new_window(0, true);
        h.run(human(1), break_pane(0, false)).unwrap();
        assert_eq!(indices(&h), [(W1, 1), (W0, 2)]);
        h.assert_selects(&[to(WindowTarget::Last, W0)]);
    }

    #[test]
    fn an_older_window_that_moves_does_not_become_the_last_one() {
        let (mut h, _rx) = Harness::viewing_three_windows();
        h.run(human(1), break_pane(0, false)).unwrap();
        h.assert_selects(&[to(WindowTarget::Last, W1)]);
        h.run(human(1), Command::KillWindow { window: W2 }).unwrap();
        assert_eq!(h.window_focus(0), (W1, Some(W0)));
    }

    #[test]
    fn breaking_out_a_sessions_last_pane_ends_that_session() {
        let (h, outcome) = emptied_a_session(break_into(1, 0, false));
        assert_eq!(
            outcome,
            Outcome::PaneBroken {
                window: W1,
                pane: P1
            }
        );
        assert_eq!(indices(&h), [(W0, 0), (W1, 1)]);
        assert_eq!(h.session(0).active, W0);
    }

    #[test]
    fn an_agents_break_keeps_the_panes_session() {
        let (mut h, _rx) = Harness::viewing_agent_split();
        h.create(Some("b"));
        h.run(agent(7), break_pane(1, false)).unwrap();
        assert_eq!(h.state.locate(P1).unwrap().session, SessionId(0));
    }

    /// `%0`, active, beside `%1`, both a person's.
    fn split_by_a_person() -> (Harness, OutboxReceiver) {
        Harness::viewing_split(&[(0, Axis::LeftRight, false)])
    }

    #[test]
    fn agent_break_pane_of_the_pane_a_person_types_into_is_denied() {
        let (mut h, _rx) = split_by_a_person();
        let denied = h.run(agent(7), break_pane(0, false));
        assert_eq!(denied_kind(&denied), Some(CommandKind::BreakPane));
        assert_eq!(h.window_of(0).layout.panes(), [P0, P1]);
        assert_eq!(h.focus_of(0), (P0, None));
        assert_eq!(h.session(0).windows.len(), 1);
        h.state.config.policy =
            Policy::with_dangerous([CommandKind::BreakPane], InputMode::OwnPanes);
        assert!(h.run(agent(7), break_pane(0, false)).is_ok());
    }

    #[test]
    fn agent_break_pane_of_its_own_active_pane_refocuses_a_neighbour() {
        let (mut h, _rx) = Harness::viewing_agent_split();
        h.human_selects(1);
        let outcome = h.run(agent(7), break_pane(1, false));
        assert_eq!(
            outcome.ok(),
            Some(Outcome::PaneBroken {
                window: W1,
                pane: P1
            })
        );
        assert_eq!(h.focus_of(0), (P0, None));
        assert_eq!(h.session(0).active, W0);
    }

    #[test]
    fn agent_break_pane_of_its_windows_only_pane_moves_the_window_like_break_pane_d() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.run(agent(7), new_window(0, false)).unwrap();
        for index in [2, 1] {
            let outcome = h.run(agent(7), break_pane(1, false));
            let moved = Outcome::PaneBroken {
                window: W1,
                pane: P1,
            };
            assert_eq!(outcome.ok(), Some(moved));
            assert_eq!(indices(&h), [(W0, 0), (W1, index)]);
            assert_eq!(h.window_focus(0), (W0, None));
        }
        h.assert_agent_owns(7, 1);
        h.assert_selects(&[to(WindowTarget::Id(W1), W1)]);
        h.run(agent(7), break_pane(1, false)).unwrap();
        assert_eq!(h.window_focus(0), (W0, None));
        let denied = h.run(agent(7), break_pane(0, false));
        assert_eq!(denied_kind(&denied), Some(CommandKind::BreakPane));
        let denied = h.run(agent(7), break_pane(1, true));
        assert_eq!(denied_kind(&denied), Some(CommandKind::SelectWindow));
    }

    #[test]
    fn a_broken_out_pane_stays_its_creators() {
        let (mut h, _rx) = Harness::viewing_agent_split();
        assert!(h.run(agent(7), break_pane(1, false)).is_ok());
        assert_eq!(h.window_of(1).id, W1);
        let stolen = h.run(agent(8), kill(1));
        assert_eq!(denied_kind(&stolen), Some(CommandKind::KillPane));
        let scroll = Command::ScrollPane { pane: P1, lines: 0 };
        assert_eq!(h.run(agent(7), scroll).ok(), Some(Outcome::PaneScrolled));
        assert_eq!(h.run(agent(7), kill(1)).ok(), Some(Outcome::PaneKilled));
    }

    #[test]
    fn agent_break_pane_focusing_needs_select_window() {
        let (mut h, _rx) = Harness::viewing_agent_split();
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
}
