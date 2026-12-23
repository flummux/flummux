//! What a mouse event does while the mouse option is off: programs that
//! asked for the mouse are told of it, and nothing else happens.

use super::{Hit, State, placed};
use crate::keys::{Button, MouseEvent, MouseKind};
use crate::model::{ClientId, Focus, Placement};

impl State {
    /// Tells programs of a mouse event of `client`, whose pointer is on a
    /// frame laid out by `placement`, and does nothing else. A press goes to
    /// the program under the pointer, if it asked for the mouse, and grabs
    /// the button for it: its drags and its release go to that program
    /// wherever the pointer is by then. A move or a turn of the wheel goes
    /// to the program under the pointer. On the status bar's row there is
    /// none: a press there only ends the grab.
    pub(super) fn pass_mouse(
        &mut self,
        client: ClientId,
        focus: Focus,
        event: MouseEvent,
        placement: &Placement,
    ) {
        let on_bar = placement.bar == Some(event.row);
        let pointer = (event.col, event.row);
        let event = placed(placement, event);
        match event.kind {
            MouseKind::Drag(button) => self.mouse_drag(client, focus, event, button, pointer),
            MouseKind::Release(button) => self.mouse_release(client, focus, event, button),
            MouseKind::Press(_) if on_bar => self.set_grab(client, None),
            MouseKind::Press(button) => self.pass_press(client, focus, event, button),
            MouseKind::Move
            | MouseKind::WheelUp
            | MouseKind::WheelDown
            | MouseKind::WheelLeft
            | MouseKind::WheelRight => {
                if !on_bar {
                    self.tell_under_pointer(client, focus, event);
                }
            }
        }
    }

    /// Tells the program under the pointer of a press of `button`, if it
    /// asked for the mouse. A press no program heard ends the grab.
    fn pass_press(&mut self, client: ClientId, focus: Focus, event: MouseEvent, button: Button) {
        let grab = match self.hit(focus, &event) {
            Hit::Pane(pane, _) if self.program_takes_mouse(pane) => {
                self.program_grab(client, focus, pane, event, button)
            }
            _ => None,
        };
        self.join_grab(client, grab, button);
    }
}

#[cfg(test)]
mod tests;
