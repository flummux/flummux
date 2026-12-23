//! Mouse events in a floating box that takes the mouse.

use std::time::Instant;

use super::State;
use crate::floating::BoxMouse;
use crate::keys::{MouseEvent, MouseKind};
use crate::model::ClientId;

impl State {
    /// Whether a box on `client`'s screen takes `event`, which arrived at
    /// `at` and which the box then acts on. A tree, which fills the window
    /// area, takes every event but those on the status bar's row of the frame
    /// the client took last. A question takes those inside its frame, the
    /// bar's row included, and leaves the rest to what they would be for
    /// without it. Neither takes the drags and the release of a button that a
    /// grab holds: they belong to whoever took its press. Neither does
    /// anything with an event while the mouse option is off or a warning or a
    /// prompt is over it.
    pub(crate) fn mouse_in_box(
        &mut self,
        client: ClientId,
        event: MouseEvent,
        at: Instant,
    ) -> bool {
        let Some(entry) = self.clients.get(&client) else {
            return false;
        };
        let on_bar = entry.placement().bar == Some(event.row);
        let Some((up, may_act)) = entry.boxes.box_at((event.col, event.row), on_bar) else {
            return false;
        };
        if self.carries_grab_on(client, event) {
            return false;
        }
        let input = BoxMouse::of(event, &up.panel);
        if let Some(input) = input
            && self.config.keys.mouse()
            && may_act
        {
            if up.float.tree().is_some() {
                self.point_in_tree(client, input);
            } else {
                self.point_in_question(client, input, at);
            }
        }
        true
    }

    /// Whether `event` is a drag or the release of a button that `client`'s
    /// grab belongs to.
    fn carries_grab_on(&self, client: ClientId, event: MouseEvent) -> bool {
        match event.kind {
            MouseKind::Drag(button) | MouseKind::Release(button) => {
                self.held_grab(client, button).is_some()
            }
            _ => false,
        }
    }

    /// Does what `input`, the mouse in the question on `client`'s screen at
    /// `at`, asks, and has the client redrawn.
    fn point_in_question(&mut self, client: ClientId, input: BoxMouse, at: Instant) {
        if let Some((boxes, screen, position)) = self.boxes_and_place(client)
            && let Some(up) = boxes.shown_question_mut()
        {
            up.point_in_question(input, at, screen, position);
            self.redraw_client(client);
        }
    }
}

#[cfg(test)]
mod tests;
