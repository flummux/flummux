//! Selecting with the mouse: a left press that copy mode takes, the drag
//! that selects from it and the release that copies, and double and triple
//! clicks, whose word or line is copied a moment later.

use std::time::{Duration, Instant};

use super::{ClientView, on_window, seen_rows, within};
use crate::command::{Actor, Command, CommandError};
use crate::copy::{AtCell, CopyAction, Motion, Pos};
use crate::keys::{Button, MouseEvent};
use crate::layout::Rect;
use crate::model::{
    Buttons, Clicks, ClientId, EdgeScroll, Focus, Grab, PaneId, Selecting, WaitingCopy,
};
use crate::screen::MouseReport;
use crate::state::State;

/// How soon after a press the next counts toward a double or triple
/// click, and how long the word or line it selects waits to be copied.
const CLICK_TIME: Duration = Duration::from_millis(300);

/// How often a selecting drag resting on the top or bottom row of the part
/// of the pane the client shows moves copy mode a line.
const EDGE_SCROLL_EVERY: Duration = Duration::from_millis(50);

/// Where a selecting drag's pointer is in its pane: see
/// [`State::drag_place`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DragPlace {
    /// The pane is no longer on show: the grab ends.
    Gone,
    /// The frame the client took last shows another window, which places
    /// nothing: the selection does not move and no edge scrolls.
    Stale,
    /// The pane's cell nearest the pointer, and the edge of the part of
    /// the pane the client shows it is at, if any (`true` the top).
    At((u16, u16), Option<bool>),
}

impl State {
    /// What a press in `pane`, drawn at `rect`, grabs. The program takes it
    /// if it asked for the mouse, its pane is not in copy mode and its
    /// report reached the pane: it hears the press now and the rest of the
    /// gesture later. A press whose report could not be encoded or that
    /// the input queue refused grabs nothing, which ends the grab it
    /// replaces. Otherwise, when the program did not ask for the mouse or
    /// its pane is in copy mode, copy mode takes a left press: a single
    /// click grabs its cell, to select from it once a drag begins, while
    /// the second or third press of a double or triple click enters copy
    /// mode, selects the word or line at once, schedules its copy
    /// [`CLICK_TIME`] later and grabs nothing. Any other button grabs
    /// nothing.
    pub(super) fn press_grab(
        &mut self,
        client: ClientId,
        focus: Focus,
        pane: PaneId,
        rect: Rect,
        event: MouseEvent,
        button: Button,
    ) -> Option<Grab> {
        let program = !self.in_copy_mode(pane)
            && self
                .pane_input_modes(pane)
                .is_some_and(|modes| modes.mouse != MouseReport::Off);
        if program {
            self.set_clicks(client, None);
            if !self.forward_mouse(client, focus, pane, event) {
                return None;
            }
            let buttons = Buttons::default().with(button);
            return Some(Grab::Program { pane, buttons });
        }
        if button != Button::Left {
            return None;
        }
        let from = within(rect, (event.col, event.row))?;
        let then = match self.click(client, pane) {
            1 => {
                return Some(Grab::Select(Selecting {
                    pane,
                    from,
                    run: None,
                    edge: None,
                }));
            }
            2 => AtCell::SelectWord,
            _ => AtCell::SelectLine,
        };
        self.ensure_copy_mode(client, pane);
        self.mouse_at(client, pane, from, then);
        let due = self.now() + CLICK_TIME;
        if let Some(run) = self.selection_run(pane)
            && let Some(entry) = self.clients.get_mut(&client)
        {
            entry.waiting_copy = Some(WaitingCopy { pane, run, due });
        }
        None
    }

    /// Counts a left press in `pane` that copy mode takes: the second or
    /// third within [`CLICK_TIME`] of the one before in the same pane makes
    /// a double or triple click, and a fourth starts again at one.
    fn click(&mut self, client: ClientId, pane: PaneId) -> u8 {
        let now = self.now();
        let before = self.clients.get(&client).and_then(|c| c.clicks);
        let count = match before {
            Some(clicks)
                if clicks.pane == pane
                    && clicks.count < 3
                    && now.saturating_duration_since(clicks.at) <= CLICK_TIME =>
            {
                clicks.count + 1
            }
            _ => 1,
        };
        self.set_clicks(
            client,
            Some(Clicks {
                pane,
                at: now,
                count,
            }),
        );
        count
    }

    /// Before a press of `client` acts, makes the copy a double or triple
    /// click left waiting, unless this press, a left one in `pressed`,
    /// turns that double click into a triple. A press anywhere but in a
    /// pane with the left button counts toward no click.
    pub(super) fn copy_before_press(&mut self, client: ClientId, pressed: Option<PaneId>) {
        let now = self.now();
        let Some(entry) = self.clients.get_mut(&client) else {
            return;
        };
        let triple = entry.clicks.is_some_and(|clicks| {
            pressed == Some(clicks.pane)
                && clicks.count == 2
                && now.saturating_duration_since(clicks.at) <= CLICK_TIME
        });
        if pressed.is_none() {
            entry.clicks = None;
        }
        if !triple && let Some(waiting) = entry.waiting_copy.take() {
            self.click_copy(client, waiting);
        }
    }

    /// Makes every double or triple click's copy that is due, and moves
    /// every selecting drag resting on a pane's edge whose step is due.
    pub(crate) fn mouse_due(&mut self) {
        let now = self.now();
        for client in self.clients_due(now, |entry| Some(entry.waiting_copy?.due)) {
            let waiting = self
                .clients
                .get_mut(&client)
                .and_then(|entry| entry.waiting_copy.take());
            if let Some(waiting) = waiting {
                self.click_copy(client, waiting);
            }
        }
        for client in self.clients_due(now, |entry| Some(edge_of(entry.grab?)?.next)) {
            self.edge_due(client);
        }
    }

    /// Takes the due step of `client`'s drag resting on a pane's edge, at
    /// the edge the pointer is on as the client now shows the window (see
    /// [`Self::drag_place`]). A pointer at no edge any more, or a frame
    /// that shows another window, stops the scrolling and leaves the drag
    /// and its selection as they are. The grab ends if the selection it
    /// began ended or its pane is no longer on show.
    fn edge_due(&mut self, client: ClientId) {
        let Some(Grab::Select(mut selecting)) = self.clients.get(&client).and_then(|c| c.grab)
        else {
            return;
        };
        let Some(edge) = selecting.edge else {
            return;
        };
        let pane = selecting.pane;
        let place = self.focus(client).map_or(DragPlace::Gone, |focus| {
            self.drag_place(client, focus, pane, edge.pointer)
        });
        let place = if self.selection_run(pane) == selecting.run {
            place
        } else {
            DragPlace::Gone
        };
        selecting.edge = match place {
            DragPlace::Gone => {
                self.set_grab(client, None);
                return;
            }
            DragPlace::Stale => None,
            DragPlace::At(cell, up) => {
                up.and_then(|up| self.edge_step(client, pane, up, cell.0, edge.pointer))
            }
        };
        self.set_grab(client, Some(Grab::Select(selecting)));
    }

    /// Stops the edge scroll of `client`'s selecting drag, if it has one,
    /// and leaves the drag and its selection as they are.
    pub(super) fn stop_edge_scroll(&mut self, client: ClientId) {
        if let Some(Grab::Select(selecting)) = self.clients.get(&client).and_then(|c| c.grab) {
            let selecting = Selecting {
                edge: None,
                ..selecting
            };
            self.set_grab(client, Some(Grab::Select(selecting)));
        }
    }

    /// When the mouse next has something to do: the first double or triple
    /// click's copy that waits, or the first step of a drag resting on a
    /// pane's edge.
    pub(crate) fn mouse_deadline(&self) -> Option<Instant> {
        let copies = self
            .clients
            .values()
            .filter_map(|entry| Some(entry.waiting_copy?.due));
        let edges = self
            .clients
            .values()
            .filter_map(|entry| Some(edge_of(entry.grab?)?.next));
        copies.chain(edges).min()
    }

    /// Makes `client`'s `waiting` copy, unless its pane is no longer on
    /// show to the client or the selection the click made ended.
    fn click_copy(&mut self, client: ClientId, waiting: WaitingCopy) {
        let pane = waiting.pane;
        if self.on_show_to(client, pane) && self.selection_run(pane) == Some(waiting.run) {
            self.mouse_copy(client, pane);
        }
    }

    fn set_clicks(&mut self, client: ClientId, clicks: Option<Clicks>) {
        if let Some(entry) = self.clients.get_mut(&client) {
            entry.clicks = clicks;
        }
    }

    /// Puts `pane` in copy mode, as `copy-mode` does, if it is not in it.
    fn ensure_copy_mode(&mut self, client: ClientId, pane: PaneId) {
        if !self.in_copy_mode(pane) {
            let enter = Command::EnterCopyMode {
                pane,
                page_up: false,
                exit_at_bottom: false,
            };
            self.mouse_command(client, enter);
        }
    }

    /// Moves the selection's free end, the copy-mode cursor, to the cell
    /// of the pane nearest the pointer, on the cell `pointer` of the
    /// client's terminal. The first drag puts the pane in copy mode if it
    /// is not in it, anchors the selection at the cell pressed and ends
    /// the client's run of clicks, so the next press is a single click.
    /// The grab ends if the pane is no longer on show, or if the selection
    /// the drag began ended. At an edge of the part of the pane the client
    /// shows, the drag also scrolls: see [`Self::drag_place`] and
    /// [`Self::drag_edge`].
    pub(super) fn drag_select(
        &mut self,
        client: ClientId,
        focus: Focus,
        mut selecting: Selecting,
        pointer: (u16, u16),
    ) {
        let pane = selecting.pane;
        let (cell, up) = match self.drag_place(client, focus, pane, pointer) {
            DragPlace::At(cell, up) => (cell, up),
            DragPlace::Stale => return self.stop_edge_scroll(client),
            DragPlace::Gone => return self.set_grab(client, None),
        };
        if selecting.run.is_none() {
            self.set_clicks(client, None);
            self.ensure_copy_mode(client, pane);
            self.mouse_at(client, pane, selecting.from, AtCell::BeginSelection);
            selecting.run = self.selection_run(pane);
        }
        if selecting.run.is_none() || self.selection_run(pane) != selecting.run {
            self.set_grab(client, None);
            return;
        }
        self.mouse_at(client, pane, cell, AtCell::Move);
        selecting.edge = self.drag_edge(client, pane, selecting.edge, up, cell.0, pointer);
        self.set_grab(client, Some(Grab::Select(selecting)));
    }

    /// Where a selecting drag's pointer, on the cell `pointer` of
    /// `client`'s terminal, is in `pane` as the client now shows the window
    /// `focus` names: the pane's cell nearest it, and whether it is on the
    /// top row of the part of the pane the client shows (`Some(true)`), on
    /// its bottom row or beyond it (`Some(false)`) or at neither edge. When
    /// the client shows no row of the pane, the pane's own top and bottom
    /// rows count: another viewer panned it out of sight, which does not
    /// hide it. [`DragPlace::Gone`] when the pane is not on show, and
    /// [`DragPlace::Stale`] when the frame the client took last shows
    /// another window than `focus`'s. A drag report and each step of the
    /// scrolling it starts both decide the edge here.
    fn drag_place(
        &self,
        client: ClientId,
        focus: Focus,
        pane: PaneId,
        pointer: (u16, u16),
    ) -> DragPlace {
        let Some(rect) = self.shown_rect(focus, pane) else {
            return DragPlace::Gone;
        };
        let ClientView::Current(placement, seen) = self.client_view(client, focus.window) else {
            return DragPlace::Stale;
        };
        let at = on_window(&placement, pointer);
        let Some(cell) = within(rect, at) else {
            return DragPlace::Gone;
        };
        let rows = seen_rows(rect, &seen).unwrap_or(rect.row..rect.bottom());
        let up = if at.1 <= rows.start {
            Some(true)
        } else if at.1.saturating_add(1) >= rows.end {
            Some(false)
        } else {
            None
        };
        DragPlace::At(cell, up)
    }

    /// The scrolling of a drag now on the top row of the pane that the
    /// client shows (`up` true), the bottom row it shows (`up` false) or
    /// neither (`None`), with the pointer on the cell `pointer` of the
    /// client's terminal and in the pane's column `col`, given what it was.
    /// A drag that reaches an edge, or the other edge, moves a line at once
    /// and then every [`EDGE_SCROLL_EVERY`]; one still on the same edge
    /// keeps its pace, however the pointer moves, and its steps follow the
    /// pointer.
    fn drag_edge(
        &mut self,
        client: ClientId,
        pane: PaneId,
        edge: Option<EdgeScroll>,
        up: Option<bool>,
        col: u16,
        pointer: (u16, u16),
    ) -> Option<EdgeScroll> {
        let up = up?;
        match edge {
            Some(edge) if edge.up == up => Some(EdgeScroll { pointer, ..edge }),
            _ => self.edge_step(client, pane, up, col, pointer),
        }
    }

    /// Moves `pane`'s copy-mode cursor a line up or down as the person at
    /// `client`, which scrolls the view once the cursor leaves it, and
    /// then to column `col` of its row, as far as that row allows: a short
    /// row on the way does not move the cursor left for good. The
    /// scrolling goes on, its next step due after [`EDGE_SCROLL_EVERY`]
    /// with the pointer on the cell `pointer` of the client's terminal,
    /// only if the step moved something.
    fn edge_step(
        &mut self,
        client: ClientId,
        pane: PaneId,
        up: bool,
        col: u16,
        pointer: (u16, u16),
    ) -> Option<EdgeScroll> {
        let before = self.copy_place(pane);
        let motion = if up {
            Motion::CursorUp
        } else {
            Motion::CursorDown
        };
        let step = Command::CopyModeAction {
            pane,
            action: CopyAction::Move(motion),
            count: 1,
            clipboard: None,
        };
        self.mouse_command(client, step);
        let row = self
            .copy_place(pane)
            .and_then(|(cursor, top)| u16::try_from(cursor.line.checked_sub(top)?).ok());
        if let Some(row) = row {
            self.mouse_at(client, pane, (col, row), AtCell::Move);
        }
        let after = self.copy_place(pane);
        (after.is_some() && after != before).then(|| EdgeScroll {
            up,
            pointer,
            next: self.now() + EDGE_SCROLL_EVERY,
        })
    }

    /// `pane`'s copy-mode cursor and the copy's line on its view's top row.
    fn copy_place(&self, pane: PaneId) -> Option<(Pos, usize)> {
        let copy = self.pane(pane)?.copy.as_ref()?;
        Some((copy.cursor(), copy.top()))
    }

    /// Copies what a drag selected, as `copy-selection-and-cancel`, once
    /// the button comes up. A press with no drag copies nothing, nor does a
    /// selection whose pane is no longer on show or that ended before the
    /// release.
    pub(super) fn release_select(&mut self, client: ClientId, focus: Focus, selecting: Selecting) {
        let pane = selecting.pane;
        let shown = self.shown_rect(focus, pane).is_some();
        if selecting.run.is_some() && shown && self.selection_run(pane) == selecting.run {
            self.mouse_copy(client, pane);
        }
    }

    /// Runs `copy-selection-and-cancel` on `pane` as the person at
    /// `client`, whose clipboard the copy goes to. A copy that fails for any
    /// reason but the pane having left copy mode or closed is shown on the
    /// client's message row, as a failed key's is.
    pub(super) fn mouse_copy(&mut self, client: ClientId, pane: PaneId) {
        let copy = Command::CopyModeAction {
            pane,
            action: CopyAction::COPY_SELECTION_AND_CANCEL,
            count: 1,
            clipboard: Some(client),
        };
        match self.dispatch(&Actor::Human { client }, copy) {
            Ok(_) => {}
            Err(err @ (CommandError::NotInCopyMode(_) | CommandError::PaneNotFound(_))) => {
                tracing::debug!(%client, "mouse copy dropped: {err}");
            }
            Err(err) => self.show_failed_key(client, &err),
        }
    }

    /// Runs a copy-mode step at `cell` of `pane`'s view as the person at
    /// `client`.
    fn mouse_at(&mut self, client: ClientId, pane: PaneId, cell: (u16, u16), then: AtCell) {
        let (col, row) = cell;
        let step = Command::CopyModeAt {
            pane,
            col,
            row,
            then,
        };
        self.mouse_command(client, step);
    }
}

/// The edge scrolling of `grab`, if it is a selecting drag resting on a
/// pane's edge.
fn edge_of(grab: Grab) -> Option<EdgeScroll> {
    match grab {
        Grab::Select(selecting) => selecting.edge,
        Grab::Border { .. } | Grab::Program { .. } => None,
    }
}
