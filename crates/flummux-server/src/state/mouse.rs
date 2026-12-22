//! Mouse events: which pane or border a pointer is over, border drags,
//! forwarding to programs that asked for the mouse, and selecting in copy
//! mode.
//!
//! Every change goes through [`State::dispatch`] as the human whose pointer it
//! is. Only the button being held and the last clicks are remembered here,
//! per client, like the key decoder's half-typed key. A gesture belongs to
//! whoever took its press: the program, or copy mode.

mod bar;
mod select;

use std::ops::Range;

use flummux_protocol::TermModes;

use super::State;
use crate::command::{Actor, Axis, Command, CommandError, Direction, PaneTarget};
use crate::keys::{Button, Key, KeyCode, Mods, MouseEvent, MouseKind, encode_key, encode_mouse};
use crate::layout::Rect;
use crate::model::{ClientId, Focus, Grab, PaneId, Placement, Window, WindowId};
use crate::screen::MouseReport;

/// How the frame a client took last lays out the window on show.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ClientView {
    /// The frame shows the window on show, or the client has taken no
    /// frame yet: how it lays the window out, and the window rows the
    /// client's terminal shows.
    Current(Placement, Range<u16>),
    /// The frame shows another window: its placement places nothing that
    /// is hit-tested or decides an edge, only the release that ends a
    /// grab, which picks no target by where it lands.
    Stale(Placement),
}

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

/// The cell of `rect` nearest the window cell `at`, column then row,
/// relative to `rect`'s corner, or `None` for a rectangle with no cells.
fn within(rect: Rect, at: (u16, u16)) -> Option<(u16, u16)> {
    if rect.cols == 0 || rect.rows == 0 {
        return None;
    }
    let col = at.0.clamp(rect.col, rect.right() - 1);
    let row = at.1.clamp(rect.row, rect.bottom() - 1);
    Some((col - rect.col, row - rect.row))
}

/// The window cell under the cell `at`, column then row, of a terminal
/// shown a frame laid out by `placement`: a row under a status bar at the
/// top is a row up, the bar's own row is the window row nearest it, and
/// the frame's offset into the window is added.
fn on_window(placement: &Placement, at: (u16, u16)) -> (u16, u16) {
    let (col, row) = at;
    let row = match placement.bar {
        Some(bar) if row == bar => bar.saturating_sub(u16::from(bar != 0)),
        Some(bar) => row.saturating_sub(u16::from(bar == 0)),
        None => row,
    };
    let (left, top) = placement.offset;
    (col.saturating_add(left), row.saturating_add(top))
}

/// The rows of `rect` among the window rows `seen`, or `None` when the two
/// share no row.
fn seen_rows(rect: Rect, seen: &Range<u16>) -> Option<Range<u16>> {
    let top = rect.row.max(seen.start);
    let bottom = rect.bottom().min(seen.end);
    (top < bottom).then_some(top..bottom)
}

/// The grab a press of `button` leaves, given the grab `held` once the
/// press made `pressed`: the press's button joins the grab of a program
/// that heard the press (its report reached the pane), on the pane it was
/// already held on; any other press replaces the grab.
fn joined(held: Option<Grab>, pressed: Option<Grab>, button: Button) -> Option<Grab> {
    match (held, pressed) {
        (Some(Grab::Program { pane, buttons }), Some(Grab::Program { pane: on, .. }))
            if pane == on =>
        {
            let buttons = buttons.with(button);
            Some(Grab::Program { pane, buttons })
        }
        _ => pressed,
    }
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
    /// session's active window from where the last frame it took started:
    /// the event's position is placed past the status bar, then moved by that
    /// offset into window coordinates first. Before its first frame a
    /// client's events are placed with no offset and no bar. An event placed
    /// with a frame that shows another window than the session's active one
    /// (another client switched it while the client's frame of the new one
    /// waited) is dropped, ends the client's run of clicks, stops the edge
    /// scroll of its selecting drag and updates where that drag's pointer
    /// was last, unless it is the release of a button the client's grab
    /// belongs to: that ends the grab as usual, a program's release placed
    /// inside its pane, as one off the pane is.
    /// A press or the wheel on the bar's row acts on the window entries of
    /// that same frame. A failure is logged, as a pointer that misses has no one to tell, except a failed
    /// copy, which is shown on the client's message row as a failed key's is.
    /// The program that heard a press hears its release, even when its pane
    /// went into copy mode meanwhile, as long as its pane is still on show to
    /// the client. A release is not sent when the pane was hidden, closed or
    /// respawned meanwhile, when a press the program did not hear replaced
    /// its grab, or when the gesture was dropped because the mouse was
    /// turned off or the client left.
    pub(crate) fn mouse(&mut self, client: ClientId, event: MouseEvent) {
        let Some(focus) = self.focus(client) else {
            return;
        };
        let pointer = (event.col, event.row);
        let placement = match self.client_view(client, focus.window) {
            ClientView::Current(placement, _) => placement,
            ClientView::Stale(placement) if self.completes_grab(client, event) => placement,
            ClientView::Stale(_) => {
                tracing::debug!(%client, "mouse event placed with a frame of another window dropped");
                if let Some(entry) = self.clients.get_mut(&client) {
                    entry.clicks = None;
                }
                self.miss_drag(client, pointer);
                return;
            }
        };
        if self.on_bar(client, focus, event, &placement) {
            return;
        }
        let (col, row) = on_window(&placement, pointer);
        let event = MouseEvent { col, row, ..event };
        match event.kind {
            MouseKind::Press(button) => self.mouse_press(client, focus, event, button, pointer),
            MouseKind::Drag(button) => self.mouse_drag(client, focus, event, button, pointer),
            MouseKind::Release(button) => self.mouse_release(client, focus, event, button),
            MouseKind::WheelUp | MouseKind::WheelDown => self.mouse_wheel(client, focus, event),
            MouseKind::Move | MouseKind::WheelLeft | MouseKind::WheelRight => {
                self.tell_under_pointer(client, focus, event);
            }
        }
    }

    /// How the frame `client` took last lays out `window`, the window on
    /// show to it, and the window rows its terminal shows: from the frame's
    /// first row, as many as the terminal has less the status bar's.
    /// [`ClientView::Stale`] when that frame shows another window.
    fn client_view(&self, client: ClientId, window: WindowId) -> ClientView {
        let Some(entry) = self.clients.get(&client) else {
            return ClientView::Current(Placement::default(), 0..0);
        };
        let placement = entry.offsets.shown(entry.tx.frame_waiting()).clone();
        if !placement.places_on(window) {
            return ClientView::Stale(placement);
        }
        let bar = u16::from(placement.bar.is_some());
        let rows = entry.size.rows.saturating_sub(bar);
        let top = placement.offset.1;
        ClientView::Current(placement, top..top.saturating_add(rows))
    }

    /// Whether `client`'s terminal should report all pointer motion: the
    /// mouse option is on and a program on show in its session's active
    /// window asked for all motion (1003).
    pub(crate) fn wants_host_motion(&self, client: ClientId) -> bool {
        if !self.config.keys.mouse() {
            return false;
        }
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

    /// The window `focus` names.
    fn focused_window(&self, focus: Focus) -> Option<&Window> {
        self.sessions
            .get(&focus.session)?
            .windows
            .get(&focus.window)
    }

    /// What is under `event`'s pointer in the window `focus` names.
    fn hit(&self, focus: Focus, event: &MouseEvent) -> Hit {
        self.focused_window(focus)
            .map_or(Hit::Nothing, |window| hit(window, event.col, event.row))
    }

    /// Ends `client`'s gesture: the button it holds, with the drag's edge
    /// scrolling, and its run of clicks, so its next press is a single
    /// click. Called by every event that ends what the gesture is bound
    /// to without the checks each mouse step makes seeing it: a tree that
    /// takes the client's mouse, a respawn of its pane, a detach, a reload
    /// that turns the mouse off and a command after which the gesture's
    /// pane is no longer on show to the client. A double or triple click's
    /// waiting copy outlives it: it is bound to the selection the click
    /// made.
    pub(in crate::state) fn end_gesture(&mut self, client: ClientId) {
        if let Some(entry) = self.clients.get_mut(&client) {
            entry.grab = None;
            entry.clicks = None;
        }
    }

    /// Ends the gesture of every client whose grab or run of clicks is on
    /// a pane no longer on show to it. A pane hidden and shown again
    /// between two mouse steps passes every step's check, so hiding ends
    /// the gesture at once.
    pub(in crate::state) fn end_hidden_gestures(&mut self) {
        let hidden: Vec<ClientId> = self
            .clients
            .iter()
            .filter(|(_, entry)| entry.grab.is_some() || entry.clicks.is_some())
            .filter(|&(&client, entry)| {
                let grabbed = entry.grab.and_then(Grab::pane);
                let clicked = entry.clicks.map(|clicks| clicks.pane);
                grabbed
                    .into_iter()
                    .chain(clicked)
                    .any(|pane| !self.on_show_to(client, pane))
            })
            .map(|(&client, _)| client)
            .collect();
        for client in hidden {
            self.end_gesture(client);
        }
    }

    /// Whether `pane` is on show to `client`.
    fn on_show_to(&self, client: ClientId, pane: PaneId) -> bool {
        self.focus(client)
            .is_some_and(|focus| self.shown_rect(focus, pane).is_some())
    }

    fn set_grab(&mut self, client: ClientId, grab: Option<Grab>) {
        if let Some(entry) = self.clients.get_mut(&client) {
            entry.grab = grab;
        }
    }

    /// `client`'s grab, if `button` is one of the buttons it belongs to:
    /// the only grab a drag or a release of `button` acts on.
    fn held_grab(&self, client: ClientId, button: Button) -> Option<Grab> {
        self.clients
            .get(&client)
            .and_then(|c| c.grab)
            .filter(|grab| grab.held_by(button))
    }

    /// Whether `event` is the release of a button `client`'s grab belongs
    /// to: it ends a gesture its press started and picks no target by
    /// where it lands, so it is acted on even when placed with a frame of
    /// another window.
    fn completes_grab(&self, client: ClientId, event: MouseEvent) -> bool {
        match event.kind {
            MouseKind::Release(button) => self.held_grab(client, button).is_some(),
            _ => false,
        }
    }

    /// Whether `client`'s grab is a border drag or a selecting drag that
    /// `button` does not hold, which leaves a press of `button` alone, as it
    /// does its drags and its release.
    fn ignores_press(&self, client: ClientId, button: Button) -> bool {
        self.clients
            .get(&client)
            .and_then(|c| c.grab)
            .is_some_and(|grab| !grab.held_by(button) && !matches!(grab, Grab::Program { .. }))
    }

    /// Ends the part of `client`'s grab that `button` holds: a program
    /// hears the release, and a selecting drag copies. The release of a
    /// button the grab does not belong to ends nothing and reaches no one:
    /// no program heard its press, and in the X10 and UTF-8 encodings,
    /// which name no button in a release, it would read as the release of
    /// the button the program did hear.
    fn mouse_release(&mut self, client: ClientId, focus: Focus, event: MouseEvent, button: Button) {
        let Some(grab) = self.held_grab(client, button) else {
            return;
        };
        let rest = match grab {
            Grab::Program { pane, buttons } => Some(buttons.without(button))
                .filter(|buttons| !buttons.is_empty())
                .map(|buttons| Grab::Program { pane, buttons }),
            Grab::Border { .. } | Grab::Select(_) => None,
        };
        self.set_grab(client, rest);
        match grab {
            Grab::Program { pane, .. } => {
                self.send_mouse(client, focus, pane, event);
            }
            Grab::Select(selecting) => self.release_select(client, focus, selecting),
            Grab::Border { .. } => {}
        }
    }

    /// Starts the gesture a press of `button` makes where it lands, unless
    /// a border drag or a selecting drag ignores it. The grab it replaces
    /// is over, unless the program that holds it heard this press too: then
    /// the press's button joins its grab. `pointer` is the cell of the
    /// client's terminal the press is on, which `event` places on the
    /// window.
    fn mouse_press(
        &mut self,
        client: ClientId,
        focus: Focus,
        event: MouseEvent,
        button: Button,
        pointer: (u16, u16),
    ) {
        if self.ignores_press(client, button) {
            return;
        }
        let hit = self.hit(focus, &event);
        let pressed = match hit {
            Hit::Pane(pane, _) if button == Button::Left => Some(pane),
            _ => None,
        };
        self.copy_before_press(client, pressed);
        match hit {
            Hit::Pane(pane, rect) => {
                if button == Button::Left && pane != focus.pane {
                    let select = Command::SelectPane {
                        window: focus.window,
                        origin: Some(focus.pane),
                        target: PaneTarget::Id(pane),
                    };
                    self.mouse_command(client, select);
                }
                let grab = if self.program_takes_mouse(pane) {
                    self.program_grab(client, focus, pane, event, button)
                } else if button == Button::Left {
                    within(rect, (event.col, event.row))
                        .and_then(|from| self.select_grab(client, pane, from, pointer))
                } else {
                    None
                };
                let held = self.clients.get(&client).and_then(|c| c.grab);
                self.set_grab(client, joined(held, grab, button));
            }
            Hit::Border(pane, axis) if button == Button::Left => {
                self.set_grab(client, Some(Grab::Border { pane, axis }));
            }
            Hit::Border(..) | Hit::Nothing => self.set_grab(client, None),
        }
    }

    /// Carries on `client`'s grab, if `button` is one of the buttons it
    /// belongs to: a drag of any other button moves no border or selection
    /// and reaches no program, which never heard its press. `pointer` is
    /// the cell of the client's terminal the drag is on, which `event`
    /// places on the window.
    fn mouse_drag(
        &mut self,
        client: ClientId,
        focus: Focus,
        event: MouseEvent,
        button: Button,
        pointer: (u16, u16),
    ) {
        match self.held_grab(client, button) {
            Some(Grab::Border { pane, axis }) => self.drag_border(client, focus, pane, axis, event),
            Some(Grab::Program { pane, .. }) => {
                self.forward_mouse(client, focus, pane, event);
            }
            Some(Grab::Select(selecting)) => {
                self.drag_select(client, focus, selecting, pointer);
            }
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

    /// Tells the program under the pointer that it moved, if it asked for all
    /// motion, or that the wheel turned sideways, if it asked for the mouse.
    /// Neither selects a pane nor touches a grab.
    fn tell_under_pointer(&mut self, client: ClientId, focus: Focus, event: MouseEvent) {
        if let Hit::Pane(pane, _) = self.hit(focus, &event) {
            self.forward_mouse(client, focus, pane, event);
        }
    }

    /// Where the wheel is routed: into the copy view of a pane in copy
    /// mode; else to the program under the pointer if it
    /// asked for the mouse; else, on the alternate screen, as arrow keys
    /// (which is how full-screen programs without mouse support are
    /// scrolled) unless the program reset alternate scroll (1007), when it
    /// does nothing; else into the pane's history.
    fn mouse_wheel(&mut self, client: ClientId, focus: Focus, event: MouseEvent) {
        let Hit::Pane(pane, _) = self.hit(focus, &event) else {
            return;
        };
        let back = event.kind == MouseKind::WheelUp;
        let lines = i32::from(WHEEL_LINES);
        let scroll = Command::ScrollPane {
            pane,
            lines: if back { lines } else { -lines },
        };
        if self.in_copy_mode(pane) {
            self.mouse_command(client, scroll);
            return;
        }
        let Some(modes) = self.pane_input_modes(pane) else {
            return;
        };
        if modes.mouse != MouseReport::Off {
            self.forward_mouse(client, focus, pane, event);
            return;
        }
        let command = if modes.alt_screen {
            if !modes.alternate_scroll {
                return;
            }
            Command::SendInput {
                pane,
                bytes: wheel_arrows(back, modes.term),
                typed: false,
            }
        } else {
            scroll
        };
        self.mouse_command(client, command);
    }

    /// Tells the program in `pane` about `event`, if it asked for events of
    /// that kind and its pane is not in copy mode, with the pointer placed
    /// inside the pane, and says whether its report reached the pane. A
    /// pane that is no longer on show ends the grab on it.
    fn forward_mouse(
        &mut self,
        client: ClientId,
        focus: Focus,
        pane: PaneId,
        event: MouseEvent,
    ) -> bool {
        !self.in_copy_mode(pane) && self.send_mouse(client, focus, pane, event)
    }

    /// Tells the program in `pane` about `event` as [`Self::forward_mouse`]
    /// does, also when its pane is in copy mode: for the release of a press
    /// the program heard. Says whether the report was encoded and the
    /// pane's input queue took it.
    fn send_mouse(
        &mut self,
        client: ClientId,
        focus: Focus,
        pane: PaneId,
        event: MouseEvent,
    ) -> bool {
        let Some(rect) = self.shown_rect(focus, pane) else {
            self.set_grab(client, None);
            return false;
        };
        let Some(modes) = self.pane_input_modes(pane) else {
            return false;
        };
        let Some(at) = within(rect, (event.col, event.row)) else {
            return false;
        };
        let Some(bytes) = encode_mouse(&event, at, modes) else {
            return false;
        };
        self.mouse_command(
            client,
            Command::SendInput {
                pane,
                bytes,
                typed: false,
            },
        )
    }

    /// Where `pane` is drawn in the window `focus` names, if it is on show
    /// there.
    fn shown_rect(&self, focus: Focus, pane: PaneId) -> Option<Rect> {
        self.focused_window(focus)?
            .visible_rects()
            .into_iter()
            .find_map(|(id, rect)| (id == pane).then_some(rect))
    }

    /// Runs `command` for `client`'s mouse, logging a refusal or failure,
    /// and says whether it ran.
    fn mouse_command(&mut self, client: ClientId, command: Command) -> bool {
        match self.dispatch(&Actor::Human { client }, command) {
            Ok(_) => true,
            Err(
                err @ (CommandError::Denied(_)
                | CommandError::PaneDead(_)
                | CommandError::WindowNotFound(_)),
            ) => {
                tracing::debug!(%client, "mouse action refused: {err}");
                false
            }
            Err(err) => {
                tracing::warn!(%client, "mouse action failed: {err}");
                false
            }
        }
    }
}

#[cfg(test)]
mod select_tests;
#[cfg(test)]
mod tests {
    use crate::outbox::OutboxReceiver;
    use flummux_protocol::{ServerMessage, Size};

    use super::super::harness::{
        Harness, P0, P1, PaneRequest, WindowId, human, panned, respawn_restarted, side_by_side,
        viewed_by_largest,
    };
    use super::*;
    use crate::command::Axis;
    use crate::model::ClientId;
    use crate::testing::config_from;

    const CLIENT: ClientId = ClientId(1);
    /// What a program says to ask for button-event tracking in SGR form.
    const PRESS: MouseKind = MouseKind::Press(Button::Left);
    const RELEASE: MouseKind = MouseKind::Release(Button::Left);
    const DRAG: MouseKind = MouseKind::Drag(Button::Left);
    const MOVE: MouseKind = MouseKind::Move;
    /// What was typed when nothing was.
    fn nothing() -> Vec<Vec<u8>> {
        Vec::new()
    }

    const WANTS_MOUSE: &[u8] = b"\x1b[?1002h\x1b[?1006h";

    fn event(kind: MouseKind, col: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind,
            col,
            row,
            mods: Mods::default(),
        }
    }

    impl Harness {
        fn mouse(&mut self, kind: MouseKind, col: u16, row: u16) {
            self.state.mouse(CLIENT, event(kind, col, row));
        }

        fn zoom(&mut self) {
            let window = WindowId(0);
            self.run(human(1), Command::ZoomPane { window }).unwrap();
        }

        fn wants_mouse(&mut self, pane: PaneId) {
            self.state.pane_output(pane, WANTS_MOUSE);
        }

        /// Presses the border between `%0` and `%1` and drags it, on row 5,
        /// to each column of `cols` in turn.
        fn drag_border(&mut self, cols: &[u16]) {
            self.mouse(PRESS, 40, 5);
            for &col in cols {
                self.mouse(DRAG, col, 5);
            }
        }

        /// How many columns `%0` has.
        fn width_of_first(&self) -> u16 {
            self.window_of(0).layout.rect_of(P0).unwrap().cols
        }
    }

    #[test]
    fn click_selects_pane() {
        let (mut h, _rx) = side_by_side();
        h.mouse(PRESS, 50, 5);
        assert_eq!(h.focus_of(0), (P1, Some(P0)));
        h.mouse(RELEASE, 50, 5);
        h.mouse(PRESS, 10, 5);
        assert_eq!(h.focus_of(0), (P0, Some(P1)));
    }

    #[test]
    fn a_click_on_a_panned_client_hits_the_pane_under_the_pointer() {
        let (mut h, _outboxes) = panned();
        h.wants_mouse(P1);
        h.state.mouse(ClientId(2), event(PRESS, 5, 5));
        assert_eq!(h.focus_of(0), (P1, Some(P0)), "column 45 of the window");
        assert_eq!(h.typed(1), [b"\x1b[<0;5;6M".to_vec()]);
        h.state.mouse(ClientId(2), event(RELEASE, 5, 5));
        h.mouse(PRESS, 5, 5);
        assert_eq!(
            h.focus_of(0).0,
            P0,
            "client 1 sees the window from column 0"
        );
    }

    #[test]
    fn a_click_is_placed_by_the_frame_the_client_was_shown() {
        let (mut h, _outboxes) = viewed_by_largest([Size::new(80, 24), Size::new(40, 10)]);
        h.settle();
        h.wants_mouse(P0);
        h.state.render_dirty();
        h.state.pane_output(P0, b"\x1b[20;1H");
        h.state.mouse(ClientId(2), event(PRESS, 0, 2));
        assert_eq!(
            h.typed(0),
            [b"\x1b[<0;1;3M".to_vec()],
            "the cursor moved after the frame, which still starts at row 0"
        );
    }

    #[test]
    fn a_click_is_placed_by_the_frame_the_client_took_not_one_still_queued() {
        let (mut h, _outboxes) = viewed_by_largest([Size::new(80, 24), Size::new(40, 24)]);
        let (tx, mut rx) = crate::outbox::channel(8);
        h.state.add_client(ClientId(3), tx, Size::new(40, 10));
        h.attach(3, Some("a")).unwrap();
        h.settle();
        h.wants_mouse(P0);
        h.state.render_dirty();
        while rx.try_recv().is_ok() {}
        h.state.pane_output(P0, b"\x1b[20;1H");
        h.state.render_dirty();
        let click_on_row_2 = |h: &mut Harness| {
            h.state.mouse(ClientId(3), event(PRESS, 0, 2));
            h.state.mouse(ClientId(3), event(RELEASE, 0, 2));
            h.typed(0).swap_remove(0)
        };
        let top = b"\x1b[<0;1;3M".to_vec();
        assert_eq!(
            click_on_row_2(&mut h),
            top,
            "the panned frame is still queued: the client shows row 0 on top"
        );
        while rx.try_recv().is_ok() {}
        assert_ne!(
            click_on_row_2(&mut h),
            top,
            "once taken, the panned frame places the click"
        );
    }

    #[test]
    fn click_on_the_active_pane_changes_nothing() {
        let (mut h, _rx) = side_by_side();
        h.mouse(PRESS, 10, 5);
        assert_eq!(h.focus_of(0), (P0, None));
    }

    #[test]
    fn only_the_left_button_selects() {
        let (mut h, _rx) = side_by_side();
        h.mouse(MouseKind::Press(Button::Right), 50, 5);
        assert_eq!(h.focus_of(0), (P0, None));
    }

    #[test]
    fn click_forwarded_when_app_wants_mouse() {
        let (mut h, _rx) = side_by_side();
        h.wants_mouse(P1);
        h.mouse(PRESS, 50, 5);
        assert_eq!(h.typed(1), [b"\x1b[<0;10;6M".to_vec()]);
        h.mouse(RELEASE, 50, 5);
        assert_eq!(h.typed(1), [b"\x1b[<0;10;6m".to_vec()]);
        assert_eq!(h.typed(0), nothing());
    }

    #[test]
    fn click_not_forwarded_when_app_does_not() {
        let (mut h, _rx) = side_by_side();
        h.mouse(PRESS, 50, 5);
        h.mouse(RELEASE, 50, 5);
        assert_eq!(h.typed(1), nothing());
        assert_eq!(h.focus_of(0).0, P1, "the click still focused the pane");
    }

    #[test]
    fn a_drag_that_leaves_the_pane_still_reaches_it_clamped() {
        let (mut h, _rx) = side_by_side();
        h.wants_mouse(P1);
        h.mouse(PRESS, 50, 5);
        h.typed(1);
        h.mouse(DRAG, 5, 30);
        assert_eq!(h.typed(1), [b"\x1b[<32;1;24M".to_vec()]);
        h.mouse(RELEASE, 5, 30);
        assert_eq!(h.typed(1), [b"\x1b[<0;1;24m".to_vec()]);
        assert_eq!(h.typed(0), nothing());
    }

    #[test]
    fn a_respawn_ends_the_grab_on_its_pane() {
        let (mut h, _rx) = side_by_side();
        h.wants_mouse(P1);
        h.mouse(PRESS, 50, 5);
        h.typed(1);
        respawn_restarted(&mut h, P1);
        h.wants_mouse(P1);
        h.mouse(DRAG, 55, 5);
        h.mouse(RELEASE, 55, 5);
        assert_eq!(h.typed(1), nothing(), "the new program pressed nothing");
    }

    #[test]
    fn drags_without_a_press_go_nowhere() {
        let (mut h, _rx) = side_by_side();
        h.wants_mouse(P1);
        h.mouse(DRAG, 50, 5);
        h.mouse(RELEASE, 50, 5);
        assert_eq!(h.typed(1), nothing());
    }

    /// Asserts that `kind` over `%1` reaches the program there, as `report`,
    /// only once it has written `asks`, that over the border or over `%0`
    /// (whose program never asked) it reaches no one, and that it does not
    /// focus.
    fn assert_reaches_only_a_program_that_asked(
        h: &mut Harness,
        kind: MouseKind,
        asks: &[u8],
        report: &[u8],
    ) {
        h.mouse(kind, 50, 5);
        assert_eq!(h.typed(1), nothing(), "before %1 asked");
        h.state.pane_output(P1, asks);
        h.mouse(kind, 50, 5);
        assert_eq!(h.typed(1), [report.to_vec()]);
        h.mouse(kind, 40, 5);
        h.mouse(kind, 10, 5);
        assert_eq!((h.typed(0), h.typed(1)), (nothing(), nothing()));
        assert_eq!(h.focus_of(0).0, P0, "{kind:?} does not focus");
    }

    #[test]
    fn wheel_goes_to_the_program_under_the_pointer_if_it_wants_the_mouse() {
        let (mut h, _rx) = side_by_side();
        let wheel = MouseKind::WheelDown;
        assert_reaches_only_a_program_that_asked(&mut h, wheel, WANTS_MOUSE, b"\x1b[<65;10;6M");
    }

    #[test]
    fn motion_goes_to_the_program_under_the_pointer_only_if_it_asked_for_all_motion() {
        let (mut h, _rx) = side_by_side();
        h.wants_mouse(P1);
        let report = b"\x1b[<35;10;6M";
        assert_reaches_only_a_program_that_asked(&mut h, MOVE, b"\x1b[?1003h", report);
    }

    /// The `HostModes` messages waiting in `rx`; every other message is
    /// dropped.
    fn host_modes(rx: &mut OutboxReceiver) -> Vec<ServerMessage> {
        std::iter::from_fn(|| rx.try_recv().ok())
            .filter(|msg| matches!(msg, ServerMessage::HostModes { .. }))
            .collect()
    }

    /// The `HostModes` the client is sent with the mouse option on.
    fn mouse_on(motion: bool) -> Vec<ServerMessage> {
        vec![ServerMessage::HostModes {
            mouse: true,
            focus_events: false,
            motion,
        }]
    }

    /// `side_by_side` with the mouse option on and `%1` asking for all
    /// motion, once the client has been told to report it.
    fn showing_a_pane_that_wants_motion() -> (Harness, OutboxReceiver) {
        let (mut h, mut rx) = side_by_side();
        h.state
            .apply_config(config_from("[options]\nmouse = true\n"));
        host_modes(&mut rx);
        h.state.pane_output(P1, b"\x1b[?1003h");
        h.state.render_dirty();
        assert_eq!(host_modes(&mut rx), mouse_on(true));
        (h, rx)
    }

    #[test]
    fn host_motion_follows_the_panes_on_show() {
        let (mut h, mut rx) = showing_a_pane_that_wants_motion();
        h.state.render_dirty();
        assert_eq!(host_modes(&mut rx), [], "sent only when it changes");
        h.zoom();
        h.state.render_dirty();
        assert_eq!(host_modes(&mut rx), mouse_on(false), "%1 is hidden");
        h.zoom();
        h.state.render_dirty();
        assert_eq!(host_modes(&mut rx), mouse_on(true), "%1 is back");

        let (mut h, mut rx) = side_by_side();
        h.state.pane_output(P1, b"\x1b[?1003h");
        h.state.render_dirty();
        assert_eq!(host_modes(&mut rx), [], "the mouse option is off");
        assert!(!h.state.wants_host_motion(CLIENT));
    }

    #[test]
    fn a_detached_client_is_not_sent_host_modes_for_motion() {
        let (mut h, mut rx) = showing_a_pane_that_wants_motion();
        let detach = Command::DetachClient {
            client: CLIENT,
            from: None,
        };
        h.run(human(1), detach).unwrap();
        h.state.render_dirty();
        assert_eq!(host_modes(&mut rx), []);
    }

    fn scrolled(h: &Harness, pane: u32) -> usize {
        h.pane(pane).screen.scroll_position().0
    }

    #[test]
    fn wheel_scrolls_history_on_primary_screen() {
        let (mut h, _rx) = side_by_side();
        h.print_lines(1, 60);
        h.mouse(MouseKind::WheelUp, 50, 5);
        assert_eq!(scrolled(&h, 1), 3);
        h.mouse(MouseKind::WheelUp, 50, 5);
        assert_eq!(scrolled(&h, 1), 6);
        h.mouse(MouseKind::WheelDown, 50, 5);
        assert_eq!(scrolled(&h, 1), 3);
        assert_eq!(h.typed(1), nothing());
        assert_eq!(
            scrolled(&h, 0),
            0,
            "only the pane under the pointer scrolls"
        );
        assert_eq!(h.focus_of(0).0, P0, "the wheel does not focus");
    }

    #[test]
    fn wheel_on_alt_screen_does_nothing_once_alternate_scroll_is_reset() {
        let (mut h, _rx) = side_by_side();
        h.state.pane_output(P1, b"\x1b[?1049h\x1b[?1007l");
        h.mouse(MouseKind::WheelUp, 50, 5);
        assert_eq!(h.typed(1), nothing());
        assert_eq!(scrolled(&h, 1), 0);
        h.state.pane_output(P1, b"\x1b[?1007h");
        h.mouse(MouseKind::WheelUp, 50, 5);
        assert_eq!(h.typed(1), [b"\x1b[A\x1b[A\x1b[A".to_vec()]);
        h.state.pane_output(P1, b"\x1b[?1007l\x1bc\x1b[?1049h");
        h.mouse(MouseKind::WheelDown, 50, 5);
        assert_eq!(h.typed(1), [b"\x1b[B\x1b[B\x1b[B".to_vec()]);
    }

    #[test]
    fn wheel_sends_arrows_on_alt_screen() {
        let (mut h, _rx) = side_by_side();
        h.print_lines(1, 60);
        h.state.pane_output(P1, b"\x1b[?1049h");
        h.mouse(MouseKind::WheelUp, 50, 5);
        assert_eq!(h.typed(1), [b"\x1b[A\x1b[A\x1b[A".to_vec()]);
        h.mouse(MouseKind::WheelDown, 50, 5);
        assert_eq!(h.typed(1), [b"\x1b[B\x1b[B\x1b[B".to_vec()]);
        h.state.pane_output(P1, b"\x1b[?1h");
        h.mouse(MouseKind::WheelUp, 50, 5);
        assert_eq!(h.typed(1), [b"\x1bOA\x1bOA\x1bOA".to_vec()]);
        assert_eq!(scrolled(&h, 1), 0);
    }

    #[test]
    fn wheel_forwarded_when_app_wants_mouse() {
        let (mut h, _rx) = side_by_side();
        h.print_lines(1, 60);
        h.wants_mouse(P1);
        h.mouse(MouseKind::WheelUp, 50, 5);
        assert_eq!(h.typed(1), [b"\x1b[<64;10;6M".to_vec()]);
        assert_eq!(scrolled(&h, 1), 0, "the app scrolls, not flummux");
    }

    /// `side_by_side` with the mouse option on and `%1`'s program having
    /// written `asks`, and what that program is told when client 1's
    /// terminal sends each of `reports`.
    fn told_of(asks: &[u8], reports: &[&[u8]]) -> Vec<Vec<u8>> {
        let (mut h, _rx) = side_by_side();
        h.state
            .apply_config(config_from("[options]\nmouse = true\n"));
        h.state.pane_output(P1, asks);
        for report in reports {
            h.input(1, report);
        }
        h.typed(1)
    }

    #[test]
    fn sideways_wheel_reports_reach_a_program_that_asked_for_the_mouse() {
        let reports: [&[u8]; 2] = [b"\x1b[<66;50;6M", b"\x1b[<67;50;6M"];
        let expected = [b"\x1b[<66;9;6M".to_vec(), b"\x1b[<67;9;6M".to_vec()];
        assert_eq!(told_of(WANTS_MOUSE, &reports), expected);
        assert_eq!(told_of(b"", &reports), nothing());
    }

    /// Puts `%1` in copy mode, once its program has asked for the mouse.
    fn copy_mode_over_a_program_that_wants_the_mouse(h: &mut Harness) {
        h.print_lines(1, 60);
        h.wants_mouse(P1);
        let enter = Command::EnterCopyMode {
            pane: P1,
            page_up: false,
            exit_at_bottom: false,
        };
        h.run(human(1), enter).unwrap();
        h.typed(1);
    }

    #[test]
    fn wheel_over_a_pane_in_copy_mode_scrolls_the_copy_even_when_the_program_wants_the_mouse() {
        let (mut h, _rx) = side_by_side();
        copy_mode_over_a_program_that_wants_the_mouse(&mut h);
        h.mouse(MouseKind::WheelUp, 50, 5);
        let pane = h.pane(1);
        assert_eq!(pane.copy.as_ref().unwrap().position(pane.size.rows).0, 3);
        assert_eq!(h.typed(1), nothing());
    }

    #[test]
    fn no_mouse_report_reaches_a_pane_in_copy_mode() {
        let (mut h, _rx) = side_by_side();
        copy_mode_over_a_program_that_wants_the_mouse(&mut h);
        h.mouse(PRESS, 50, 5);
        h.mouse(DRAG, 51, 5);
        h.mouse(RELEASE, 51, 5);
        assert_eq!(h.typed(1), nothing());
        assert_eq!(h.focus_of(0).0, P1, "the click still selects the pane");
    }

    #[test]
    fn thumb_button_reports_reach_a_program_that_asked_for_the_mouse() {
        let reports: [&[u8]; 4] = [
            b"\x1b[<128;50;6M",
            b"\x1b[<128;50;6m",
            b"\x1b[<129;50;6M",
            b"\x1b[<129;50;6m",
        ];
        let expected: [&[u8]; 4] = [
            b"\x1b[<128;9;6M",
            b"\x1b[<128;9;6m",
            b"\x1b[<129;9;6M",
            b"\x1b[<129;9;6m",
        ];
        assert_eq!(told_of(WANTS_MOUSE, &reports), expected.map(<[u8]>::to_vec));
        assert_eq!(told_of(b"", &reports), nothing());
    }

    #[test]
    fn the_sideways_wheel_goes_to_the_program_under_the_pointer_if_it_wants_the_mouse() {
        for (kind, report) in [
            (MouseKind::WheelLeft, b"\x1b[<66;10;6M"),
            (MouseKind::WheelRight, b"\x1b[<67;10;6M"),
        ] {
            let (mut h, _rx) = side_by_side();
            assert_reaches_only_a_program_that_asked(&mut h, kind, WANTS_MOUSE, report);
        }
    }

    /// Turns the wheel to each side over `%1` and asserts that nothing is
    /// typed into it and that neither its view nor its copy moved.
    fn assert_sideways_wheel_does_nothing(h: &mut Harness) {
        let view = |h: &Harness| {
            let pane = h.pane(1);
            let copy = pane.copy.as_ref().map(|copy| copy.position(pane.size.rows));
            (scrolled(h, 1), copy)
        };
        let before = view(h);
        h.mouse(MouseKind::WheelLeft, 50, 5);
        h.mouse(MouseKind::WheelRight, 50, 5);
        assert_eq!(h.typed(1), nothing());
        assert_eq!(view(h), before);
    }

    #[test]
    fn the_sideways_wheel_scrolls_nothing_and_types_no_arrow_keys() {
        let (mut h, _rx) = side_by_side();
        h.print_lines(1, 60);
        h.mouse(MouseKind::WheelUp, 50, 5);
        assert_sideways_wheel_does_nothing(&mut h);
        h.state.pane_output(P1, b"\x1b[?1049h");
        assert_sideways_wheel_does_nothing(&mut h);
    }

    #[test]
    fn the_sideways_wheel_over_a_pane_in_copy_mode_does_nothing() {
        let (mut h, _rx) = side_by_side();
        copy_mode_over_a_program_that_wants_the_mouse(&mut h);
        h.mouse(MouseKind::WheelUp, 50, 5);
        assert_sideways_wheel_does_nothing(&mut h);
    }

    #[test]
    fn drag_border_resizes() {
        let (mut h, _rx) = side_by_side();
        assert_eq!(h.width_of_first(), 40);
        h.drag_border(&[50]);
        assert_eq!(h.width_of_first(), 50);
        h.mouse(DRAG, 20, 9);
        assert_eq!(h.width_of_first(), 20);
        assert_eq!(h.focus_of(0), (P0, None), "dragging does not focus");
        assert_eq!(h.typed(0).len() + h.typed(1).len(), 0);
    }

    #[test]
    fn a_drag_in_one_batch_resizes_each_pane_once() {
        let (mut h, _rx) = side_by_side();
        h.drag_border(&[50, 45]);
        assert_eq!(
            h.width_of_first(),
            45,
            "the drag follows the layout, not the panes"
        );
        assert_eq!(h.requests(0), [] as [PaneRequest; 0]);
        h.settle();
        assert_eq!(h.requests(0), [PaneRequest::Resize(Size::new(45, 24))]);
        assert_eq!(h.requests(1), [PaneRequest::Resize(Size::new(34, 24))]);
    }

    #[test]
    fn release_ends_drag() {
        let (mut h, _rx) = side_by_side();
        h.drag_border(&[50]);
        h.mouse(RELEASE, 50, 5);
        h.mouse(DRAG, 60, 5);
        assert_eq!(h.width_of_first(), 50);
    }

    #[test]
    fn a_border_between_stacked_panes_drags_vertically() {
        let (mut h, _rx) = Harness::viewing_split(&[(0, Axis::TopBottom, false)]);
        let height = |h: &Harness| h.window_of(0).layout.rect_of(P0).unwrap().rows;
        assert_eq!(height(&h), 12);
        h.mouse(PRESS, 7, 12);
        h.mouse(DRAG, 7, 18);
        assert_eq!(height(&h), 18);
    }

    #[test]
    fn an_inner_border_moves_instead_of_the_outer_one() {
        let (mut h, _rx) = Harness::viewing_split(&[(0, Axis::LeftRight, false)]);
        h.split(0, Axis::LeftRight, false);
        let rects = h.window_of(0).layout.rects();
        let width = |h: &Harness, pane: PaneId| h.window_of(0).layout.rect_of(pane).unwrap().cols;
        assert_eq!(rects.len(), 3);
        let (inner, outer) = (PaneId(2), P1);
        assert_eq!(width(&h, P0), 20);
        assert_eq!(width(&h, inner), 19);
        h.mouse(PRESS, 20, 5);
        h.mouse(DRAG, 30, 5);
        assert_eq!(width(&h, P0), 30);
        assert_eq!(width(&h, inner), 9);
        assert_eq!(width(&h, outer), 39);
    }

    #[test]
    fn only_the_left_button_drags_a_border() {
        for button in [Button::Right, Button::Back] {
            let (mut h, _rx) = side_by_side();
            h.mouse(MouseKind::Press(button), 40, 5);
            h.mouse(MouseKind::Drag(button), 50, 5);
            assert_eq!(h.width_of_first(), 40, "{button:?}");
        }
    }

    /// Drags to column 55 and checks the hidden panes were not resized and the
    /// window is still zoomed.
    fn assert_zoomed_drag_resizes_nothing(h: &mut Harness) {
        h.mouse(DRAG, 55, 5);
        assert!(h.window_of(0).zoomed, "no resize of hidden panes");
        assert_eq!(h.width_of_first(), 40);
    }

    #[test]
    fn click_on_zoomed_window_hits_only_the_zoomed_pane() {
        let (mut h, _rx) = side_by_side();
        h.wants_mouse(P1);
        h.zoom();
        assert!(h.window_of(0).zoomed);
        h.mouse(PRESS, 60, 5);
        assert_eq!(h.focus_of(0), (P0, None), "the hidden pane was not hit");
        assert!(h.window_of(0).zoomed, "a click does not unzoom");
        assert_eq!(h.typed(1), nothing());
        h.mouse(RELEASE, 60, 5);
        h.mouse(PRESS, 40, 5);
        assert_zoomed_drag_resizes_nothing(&mut h);
    }

    #[test]
    fn zooming_ends_a_border_drag() {
        let (mut h, _rx) = side_by_side();
        h.mouse(PRESS, 40, 5);
        h.zoom();
        assert_zoomed_drag_resizes_nothing(&mut h);
    }

    #[test]
    fn a_pane_that_goes_away_mid_drag_ends_it_without_panicking() {
        let (mut h, _rx) = side_by_side();
        h.mouse(PRESS, 40, 5);
        h.run(human(1), Command::KillPane { pane: P0 }).unwrap();
        h.mouse(DRAG, 50, 5);
        h.mouse(RELEASE, 50, 5);
        h.wants_mouse(P1);
        h.mouse(PRESS, 10, 5);
        h.mouse(DRAG, 60, 5);
        h.mouse(RELEASE, 60, 5);
        assert!(h.window_of(1).layout.rect_of(P1).is_some());
    }

    #[test]
    fn events_outside_any_pane_or_before_attaching_are_ignored() {
        let (mut h, _rx) = side_by_side();
        h.mouse(PRESS, 200, 100);
        h.mouse(RELEASE, 200, 100);
        h.state.mouse(ClientId(9), event(MouseKind::WheelUp, 0, 0));
        assert_eq!(h.typed(0), nothing());
        assert_eq!(h.typed(1), nothing());
        assert_eq!(h.focus_of(0), (P0, None));
    }

    #[test]
    fn an_empty_pane_takes_no_coordinates() {
        let empty = Rect {
            col: 3,
            row: 3,
            cols: 0,
            rows: 0,
        };
        assert_eq!(within(empty, (3, 3)), None);
    }

    #[test]
    fn the_rows_seen_of_a_pane_are_those_it_shares_with_the_view() {
        let pane = Rect {
            col: 0,
            row: 0,
            cols: 80,
            rows: 12,
        };
        assert_eq!(seen_rows(pane, &(5..15)), Some(5..12), "overlapping");
        assert_eq!(seen_rows(pane, &(0..24)), Some(0..12), "the whole pane");
        assert_eq!(seen_rows(pane, &(12..22)), None, "touching");
        assert_eq!(seen_rows(pane, &(14..24)), None, "disjoint below");
        let below = Rect { row: 14, ..pane };
        assert_eq!(seen_rows(below, &(0..10)), None, "disjoint above");
        assert_eq!(seen_rows(below, &(0..15)), Some(14..15), "one row");
    }

    #[test]
    fn a_reload_that_keeps_the_mouse_on_keeps_a_border_drag() {
        let (mut h, _rx) = side_by_side();
        h.mouse(PRESS, 40, 5);
        h.state
            .apply_config(config_from("[options]\nmouse = true\n"));
        h.mouse(DRAG, 50, 5);
        assert_eq!(h.width_of_first(), 50);
    }

    #[test]
    fn a_reload_that_turns_the_mouse_off_ends_a_drag() {
        let (mut h, _rx) = side_by_side();
        h.mouse(PRESS, 40, 5);
        h.state
            .apply_config(config_from("[options]\nmouse = false\n"));
        h.mouse(DRAG, 50, 5);
        assert_eq!(h.width_of_first(), 40);
    }

    #[test]
    fn forwarded_mouse_reports_do_not_return_a_scrolled_pane_to_live_output() {
        let (mut h, _rx) = side_by_side();
        h.print_lines(1, 60);
        h.run(human(1), Command::ScrollPane { pane: P1, lines: 5 })
            .unwrap();
        h.wants_mouse(P1);
        h.mouse(PRESS, 50, 5);
        assert_eq!(h.typed(1).len(), 1);
        assert_eq!(scrolled(&h, 1), 5);
    }
}
