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
mod tests;
