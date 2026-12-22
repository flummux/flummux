//! How much of the mouse each client's host terminal is asked to report.

use super::State;
use crate::model::ClientId;
use crate::screen::MouseReport;

impl State {
    /// How much of the mouse `client`'s terminal should report: with the
    /// mouse option on, all motion while a program on show in its session's
    /// active window asked for that (1003), and otherwise clicks and drags;
    /// with it off, nothing.
    pub(crate) fn host_mouse(&self, client: ClientId) -> MouseReport {
        if !self.config.keys.mouse() {
            return MouseReport::Off;
        }
        if self.shows_a_program_that_wants_motion(client) {
            MouseReport::Motion
        } else {
            MouseReport::Drag
        }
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
