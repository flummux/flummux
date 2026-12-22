//! Mouse events on the row of the terminal the status bar takes.

use super::State;
use crate::command::{Command, WindowTarget};
use crate::keys::{Button, MouseEvent, MouseKind};
use crate::model::{ClientId, Focus, Placement};

impl State {
    /// Whether `event` is a press, a move or the wheel on the row of
    /// `client`'s terminal that the status bar of the frame laid out by
    /// `placement` takes, which the window does not see (a press there also
    /// ends the grab and the run of clicks and makes a waiting copy, as a
    /// press on nothing does, unless the grab ignores it). A left press on
    /// another window's entry selects that window, and the wheel over any
    /// entry selects the previous (up) or next (down) window, as `focus`'s
    /// session's `select-window` would for that person. A sideways turn of
    /// the wheel does nothing there, over an entry or not. A drag or a release
    /// there goes on to the window row nearest it, so it still ends what it
    /// is part of: see [`on_window`](super::on_window).
    pub(super) fn on_bar(
        &mut self,
        client: ClientId,
        focus: Focus,
        event: MouseEvent,
        placement: &Placement,
    ) -> bool {
        if placement.bar != Some(event.row) {
            return false;
        }
        let over = placement.window_at(event.col);
        match event.kind {
            MouseKind::Press(button) => {
                if !self.ignores_press(client, button) {
                    self.copy_before_press(client, None);
                    self.set_grab(client, None);
                    let clicked = over.filter(|&window| window != focus.window);
                    if let (Button::Left, Some(window)) = (button, clicked) {
                        self.select_by_mouse(client, focus, WindowTarget::Id(window));
                    }
                }
                true
            }
            MouseKind::WheelUp | MouseKind::WheelDown if over.is_some() => {
                let up = event.kind == MouseKind::WheelUp;
                let target = if up {
                    WindowTarget::Previous
                } else {
                    WindowTarget::Next
                };
                self.select_by_mouse(client, focus, target);
                true
            }
            MouseKind::Drag(_) | MouseKind::Release(_) => false,
            MouseKind::Move
            | MouseKind::WheelUp
            | MouseKind::WheelDown
            | MouseKind::WheelLeft
            | MouseKind::WheelRight => true,
        }
    }

    /// Selects `target` in `focus`'s session as the human at `client`.
    fn select_by_mouse(&mut self, client: ClientId, focus: Focus, target: WindowTarget) {
        let select = Command::SelectWindow {
            session: focus.session,
            target,
        };
        self.mouse_command(client, select);
    }
}

#[cfg(test)]
mod tests;
