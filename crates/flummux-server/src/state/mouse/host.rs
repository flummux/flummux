//! How much of the mouse each client's host terminal is asked to report.

use super::State;
use crate::model::{ClientId, Focus};
use crate::screen::MouseReport;

impl State {
    /// How much of the mouse `client`'s terminal should report: with the
    /// mouse option on, all motion while a program on show in its session's
    /// active window asked for that (1003), and otherwise clicks and drags;
    /// with it off, what the program in the session's active pane asked for,
    /// or nothing while that pane is in copy mode or covered.
    pub(crate) fn host_mouse(&self, client: ClientId) -> MouseReport {
        if !self.config.keys.mouse() {
            return self
                .focus(client)
                .filter(|&focus| !self.is_covered(client, focus))
                .filter(|focus| !self.in_copy_mode(focus.pane))
                .and_then(|focus| self.pane_input_modes(focus.pane))
                .map_or(MouseReport::Off, |modes| modes.mouse);
        }
        if self.shows_a_program_that_wants_motion(client) {
            MouseReport::Motion
        } else {
            MouseReport::Drag
        }
    }

    /// Whether a box that takes input or the pane numbers are on `client`'s
    /// screen, over the panes of the window `focus` names. A message box
    /// that lets keys through lets the mouse through too.
    fn is_covered(&self, client: ClientId, focus: Focus) -> bool {
        self.clients.get(&client).is_some_and(|entry| {
            let numbers = entry.picker.map(|picker| picker.window);
            entry.box_taker().is_some() || numbers == Some(focus.window)
        })
    }

    /// Whether a program on show to `client` asked for all motion.
    fn shows_a_program_that_wants_motion(&self, client: ClientId) -> bool {
        let Some(window) = self
            .focus(client)
            .and_then(|focus| self.focused_window(focus))
        else {
            return false;
        };
        window.visible_rects().into_iter().any(|(id, _)| {
            window
                .panes
                .get(&id)
                .is_some_and(|pane| pane.screen.pane_modes().mouse == MouseReport::Motion)
        })
    }
}

#[cfg(test)]
mod tests;
