//! Mouse events: which pane or border a pointer is over, border drags, and
//! forwarding to programs that asked for the mouse.
//!
//! Every change goes through [`State::dispatch`] as the human whose pointer it
//! is. Only the button being held is remembered here, per client, like the
//! key decoder's half-typed key.

use flummux_protocol::TermModes;

use super::State;
use crate::command::{Actor, Axis, Command, CommandError, Direction, PaneTarget};
use crate::keys::{Button, Key, KeyCode, Mods, MouseEvent, MouseKind, encode_key, encode_mouse};
use crate::layout::Rect;
use crate::model::{ClientId, Focus, Grab};
use crate::model::{PaneId, Window};
use crate::screen::MouseReport;

/// What is under a pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hit {
    /// A pane and where it is.
    Pane(PaneId, Rect),
    /// A border, named by the pane against it on its first side.
    Border(PaneId, Axis),
    /// Nothing that takes the mouse.
    Nothing,
}

/// What is at `col`, `row` of `window` as it is drawn now: when it is zoomed,
/// only the zoomed pane.
fn hit(window: &Window, col: u16, row: u16) -> Hit {
    if let Some((pane, rect)) = window
        .visible_rects()
        .into_iter()
        .find(|(_, rect)| rect.contains(col, row))
    {
        return Hit::Pane(pane, rect);
    }
    let Some(separator) = window
        .visible_separators()
        .into_iter()
        .find(|separator| separator.rect.contains(col, row))
    else {
        return Hit::Nothing;
    };
    let line = separator.rect;
    let touches = |rect: Rect| match separator.axis {
        Axis::LeftRight => {
            rect.right() == line.col && rect.row < line.bottom() && line.row < rect.bottom()
        }
        Axis::TopBottom => {
            rect.bottom() == line.row && rect.col < line.right() && line.col < rect.right()
        }
    };
    window
        .layout
        .rects()
        .into_iter()
        .find(|(_, rect)| touches(*rect))
        .map_or(Hit::Nothing, |(pane, _)| Hit::Border(pane, separator.axis))
}

/// The cell of `rect` nearest `event`, relative to `rect`'s corner, or
/// `None` for a rectangle with no cells.
fn within(rect: Rect, event: &MouseEvent) -> Option<(u16, u16)> {
    if rect.cols == 0 || rect.rows == 0 {
        return None;
    }
    let col = event.col.clamp(rect.col, rect.right() - 1);
    let row = event.row.clamp(rect.row, rect.bottom() - 1);
    Some((col - rect.col, row - rect.row))
}

/// How many lines, or arrow keys, one notch of the wheel moves.
const WHEEL_LINES: u8 = 3;

/// The arrow keys one notch of the wheel stands for: Up when scrolling back.
fn wheel_arrows(back: bool, modes: TermModes) -> Vec<u8> {
    let direction = if back { Direction::Up } else { Direction::Down };
    let key = Key {
        code: KeyCode::Arrow(direction),
        mods: Mods::default(),
    };
    encode_key(key, modes).repeat(usize::from(WHEEL_LINES))
}

impl State {
    /// Acts on a mouse event of `client`, which is looking at its attached
    /// session's active window. A failure is logged: a pointer that misses
    /// has no one to tell.
    pub(crate) fn mouse(&mut self, client: ClientId, event: MouseEvent) {
        let Some(focus) = self.focus(client) else {
            return;
        };
        match event.kind {
            MouseKind::Press(button) => self.mouse_press(client, focus, event, button),
            MouseKind::Drag(_) => self.mouse_drag(client, focus, event),
            MouseKind::Release(_) => {
                let grab = self.clients.get_mut(&client).and_then(|c| c.grab.take());
                if let Some(Grab::Pane(pane)) = grab {
                    self.forward_mouse(client, focus, pane, event);
                }
            }
            MouseKind::WheelUp | MouseKind::WheelDown => self.mouse_wheel(client, focus, event),
        }
    }

    /// The window `focus` names.
    fn focused_window(&self, focus: Focus) -> Option<&Window> {
        self.sessions
            .get(&focus.session)?
            .windows
            .get(&focus.window)
    }

    fn set_grab(&mut self, client: ClientId, grab: Option<Grab>) {
        if let Some(entry) = self.clients.get_mut(&client) {
            entry.grab = grab;
        }
    }

    fn mouse_press(&mut self, client: ClientId, focus: Focus, event: MouseEvent, button: Button) {
        let hit = self
            .focused_window(focus)
            .map_or(Hit::Nothing, |window| hit(window, event.col, event.row));
        match hit {
            Hit::Pane(pane, _) => {
                self.set_grab(client, Some(Grab::Pane(pane)));
                if button == Button::Left && pane != focus.pane {
                    let select = Command::SelectPane {
                        window: focus.window,
                        origin: Some(focus.pane),
                        target: PaneTarget::Id(pane),
                    };
                    self.mouse_command(client, select);
                }
                self.forward_mouse(client, focus, pane, event);
            }
            Hit::Border(pane, axis) if button == Button::Left => {
                self.set_grab(client, Some(Grab::Border { pane, axis }));
            }
            Hit::Border(..) | Hit::Nothing => self.set_grab(client, None),
        }
    }

    fn mouse_drag(&mut self, client: ClientId, focus: Focus, event: MouseEvent) {
        match self.clients.get(&client).and_then(|c| c.grab) {
            Some(Grab::Border { pane, axis }) => self.drag_border(client, focus, pane, axis, event),
            Some(Grab::Pane(pane)) => self.forward_mouse(client, focus, pane, event),
            None => {}
        }
    }

    /// Moves the border `pane` has on its far side along `axis` to the
    /// pointer. A drag whose pane left the window, or whose window got zoomed,
    /// is over: resizing would unzoom a window the user just zoomed.
    fn drag_border(
        &mut self,
        client: ClientId,
        focus: Focus,
        pane: PaneId,
        axis: Axis,
        event: MouseEvent,
    ) {
        let rect = self
            .focused_window(focus)
            .filter(|window| !window.zoomed)
            .and_then(|window| window.layout.rect_of(pane));
        let Some(rect) = rect else {
            self.set_grab(client, None);
            return;
        };
        let (edge, pointer, back, forward) = match axis {
            Axis::LeftRight => (rect.right(), event.col, Direction::Left, Direction::Right),
            Axis::TopBottom => (rect.bottom(), event.row, Direction::Up, Direction::Down),
        };
        let delta = i32::from(pointer) - i32::from(edge);
        if delta == 0 {
            return;
        }
        let resize = Command::ResizePane {
            pane,
            direction: if delta > 0 { forward } else { back },
            cells: u16::try_from(delta.unsigned_abs()).unwrap_or(u16::MAX),
        };
        self.mouse_command(client, resize);
    }

    /// Where the wheel is routed: to the program under the pointer if it
    /// asked for the mouse; else, on the alternate screen, as arrow keys,
    /// which is how full-screen programs without mouse support are scrolled;
    /// else into the pane's history.
    fn mouse_wheel(&mut self, client: ClientId, focus: Focus, event: MouseEvent) {
        let hit = self
            .focused_window(focus)
            .map_or(Hit::Nothing, |window| hit(window, event.col, event.row));
        let Hit::Pane(pane, _) = hit else {
            return;
        };
        let Some(modes) = self.pane_input_modes(pane) else {
            return;
        };
        if modes.mouse != MouseReport::Off {
            self.forward_mouse(client, focus, pane, event);
            return;
        }
        let back = event.kind == MouseKind::WheelUp;
        let command = if modes.alt_screen {
            Command::SendInput {
                pane,
                bytes: wheel_arrows(back, modes.term),
                typed: false,
            }
        } else {
            let lines = i32::from(WHEEL_LINES);
            Command::ScrollPane {
                pane,
                lines: if back { lines } else { -lines },
            }
        };
        self.mouse_command(client, command);
    }

    /// Tells the program in `pane` about `event`, if it asked for events of
    /// that kind, with the pointer placed inside the pane. A pane that is no
    /// longer on show ends the grab on it.
    fn forward_mouse(&mut self, client: ClientId, focus: Focus, pane: PaneId, event: MouseEvent) {
        let rect = self.focused_window(focus).and_then(|window| {
            let shown = window.visible_rects();
            shown
                .into_iter()
                .find_map(|(id, rect)| (id == pane).then_some(rect))
        });
        let Some(rect) = rect else {
            self.set_grab(client, None);
            return;
        };
        let Some(modes) = self.pane_input_modes(pane) else {
            return;
        };
        let Some(at) = within(rect, &event) else {
            return;
        };
        let Some(bytes) = encode_mouse(&event, at, modes) else {
            return;
        };
        self.mouse_command(
            client,
            Command::SendInput {
                pane,
                bytes,
                typed: false,
            },
        );
    }

    fn mouse_command(&mut self, client: ClientId, command: Command) {
        match self.dispatch(&Actor::Human { client }, command) {
            Ok(_) => {}
            Err(err @ CommandError::Denied(_)) => {
                tracing::debug!(%client, "mouse action refused: {err}");
            }
            Err(err) => tracing::warn!(%client, "mouse action failed: {err}"),
        }
    }
}

#[cfg(test)]
mod tests;
