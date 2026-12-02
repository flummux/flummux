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
        layout.split(pane, new, axis).map_err(layout_error)?;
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
        self.relayout(loc.session);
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
        self.relayout(loc.session);
        false
    }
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
mod tests;
