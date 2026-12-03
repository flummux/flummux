//! Opening windows, and closing them when their last pane exits.

use std::collections::BTreeSet;

use super::panes::withdraw;
use super::{PaneLoc, Start, State, move_focus};
use crate::command::{Actor, CommandError, Outcome, WindowTarget};
use crate::layout::{Removal, cycle};
use crate::model::{PaneId, Session, SessionId, Window, WindowId};

impl State {
    pub(super) fn new_window(
        &mut self,
        actor: &Actor,
        session: SessionId,
        start: Start,
        focus: bool,
    ) -> Result<Outcome, CommandError> {
        let target = self.session(session)?;
        let index = lowest_free_index(target, self.config.windows.base_index);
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

    pub(super) fn break_pane(
        &mut self,
        pane: PaneId,
        focus: bool,
    ) -> Result<Outcome, CommandError> {
        let loc = self.locate(pane).ok_or(CommandError::PaneNotFound(pane))?;
        let old = self.window(loc).ok_or(CommandError::PaneNotFound(pane))?;
        let in_layout = old.layout.panes();
        if !old.panes.contains_key(&pane) || !in_layout.contains(&pane) {
            return Err(CommandError::PaneNotFound(pane));
        }
        if in_layout.len() < 2 {
            return Err(CommandError::OnlyPane);
        }
        let session_size = self.session(loc.session)?.size;
        let old = self
            .window_mut(loc)
            .ok_or(CommandError::PaneNotFound(pane))?;
        let taken = match withdraw(old, pane) {
            (Removal::Removed, Some(taken)) => taken,
            (removal, _) => {
                tracing::error!(%pane, ?removal, "a pane that was checked is not in its window");
                return Err(CommandError::PaneNotFound(pane));
            }
        };
        let window = self.take_window_id();
        let base = self.config.windows.base_index;
        let session = self.session_mut(loc.session)?;
        let index = lowest_free_index(session, base);
        let mut broken = Window::new(window, index, taken);
        broken.layout.set_size(session_size);
        session.windows.insert(window, broken);
        if focus {
            select(session, window);
        }
        self.relayout(loc.session);
        Ok(Outcome::PaneBroken { window })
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

    /// Removes the window at `loc`, whose last pane exited. If it was
    /// active, the session falls back to its last window, otherwise the
    /// nearest lower index, otherwise the nearest higher one; with no
    /// windows left the session ends. With `renumber-windows` the rest are
    /// then renumbered from `base-index`. Returns whether it ended.
    pub(super) fn remove_window(&mut self, loc: PaneLoc) -> bool {
        let options = self.config.windows;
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
        if options.renumber {
            renumber(session, options.base_index);
        }
        session.dirty = true;
        false
    }
}

/// Gives the windows of `session` consecutive indices from `base`, keeping
/// their order.
fn renumber(session: &mut Session, base: u32) {
    let mut order: Vec<(u32, WindowId)> =
        session.windows.values().map(|w| (w.index, w.id)).collect();
    order.sort_unstable();
    for (offset, (_, id)) in (0u32..).zip(order) {
        if let Some(window) = session.windows.get_mut(&id) {
            window.index = base.saturating_add(offset);
        }
    }
}

/// The smallest index from `base` up that no window of `session` has.
fn lowest_free_index(session: &Session, base: u32) -> u32 {
    let used: BTreeSet<u32> = session.windows.values().map(|w| w.index).collect();
    let mut free = base;
    while used.contains(&free) {
        match free.checked_add(1) {
            Some(next) => free = next,
            None => break,
        }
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
        WindowTarget::Index(index) => session
            .windows
            .values()
            .find(|window| window.index == index)
            .map(|window| window.id)
            .ok_or(CommandError::WindowIndexNotFound(index)),
        WindowTarget::Next => Ok(step(true)),
        WindowTarget::Previous => Ok(step(false)),
        WindowTarget::Last => session.last_window.ok_or(CommandError::NoLastWindow),
    }
}

/// Makes `window` the active window of `session`, remembering the one it
/// moved from.
pub(super) fn select(session: &mut Session, window: WindowId) {
    move_focus(&mut session.active, &mut session.last_window, window);
}

#[cfg(test)]
mod tests;
