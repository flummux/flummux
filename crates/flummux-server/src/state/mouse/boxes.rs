//! Mouse events in a floating box that takes the mouse.

use super::State;
use crate::floating::BoxMouse;
use crate::keys::MouseEvent;
use crate::model::ClientId;

impl State {
    /// Whether a box on `client`'s screen takes `event`, which it then acts
    /// on. The one kind of box that takes the mouse is a tree, which fills
    /// the window area: it takes every event but those on the status bar's
    /// row of the frame the client took last. It does nothing with one while
    /// the mouse option is off or a box over it takes the client's keys.
    pub(crate) fn mouse_in_box(&mut self, client: ClientId, event: MouseEvent) -> bool {
        let Some(entry) = self.clients.get(&client) else {
            return false;
        };
        let Some(up) = entry.boxes.top_taking_mouse() else {
            return false;
        };
        if entry.placement().bar == Some(event.row) {
            return false;
        }
        let input = BoxMouse::of(event, &up.panel);
        if let Some(input) = input
            && self.config.keys.mouse()
            && self.tree_has_keys(client)
        {
            self.point_in_tree(client, input);
        }
        true
    }
}
