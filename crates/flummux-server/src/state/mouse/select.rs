//! Selecting with the mouse: a left press that copy mode takes, the drag
//! that selects from it and the release that copies, and double and triple
//! clicks, whose word or line is copied a moment later.

use std::time::{Duration, Instant};

use super::within;
use crate::command::{Actor, Command, CommandError};
use crate::copy::{AtCell, CopyAction};
use crate::keys::{Button, MouseEvent};
use crate::layout::Rect;
use crate::model::{ClientId, Clicks, Focus, Grab, PaneId, Selecting};
use crate::screen::MouseReport;
use crate::state::State;

/// How soon after a press the next counts toward a double or triple
/// click, and how long the word or line it selects waits to be copied.
const CLICK_TIME: Duration = Duration::from_millis(300);

impl State {
    /// What a press in `pane`, drawn at `rect`, grabs. The program takes it
    /// if it asked for the mouse and its pane is not in copy mode: it hears
    /// the press now and the rest of the gesture later. Otherwise copy mode
    /// takes a left press, to select from its cell once a drag begins; any
    /// other button grabs nothing.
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
            self.forward_mouse(client, focus, pane, event);
            return Some(Grab::Program(pane));
        }
        if button != Button::Left {
            return None;
        }
        let from = within(rect, &event)?;
        let then = match self.click(client, pane) {
            1 => {
                return Some(Grab::Select(Selecting {
                    pane,
                    from,
                    started: false,
                }));
            }
            2 => AtCell::SelectWord,
            _ => AtCell::SelectLine,
        };
        self.ensure_copy_mode(client, pane);
        self.mouse_at(client, pane, from, then);
        if self.in_copy_mode(pane) {
            let due = self.now() + CLICK_TIME;
            if let Some(clicks) = self.clients.get_mut(&client).and_then(|c| c.clicks.as_mut()) {
                clicks.copy_due = Some(due);
            }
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
                copy_due: None,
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
        let Some(clicks) = self.clients.get(&client).and_then(|c| c.clicks) else {
            return;
        };
        let triple = pressed == Some(clicks.pane)
            && clicks.count == 2
            && now.saturating_duration_since(clicks.at) <= CLICK_TIME;
        if clicks.copy_due.is_some() && !triple {
            self.set_clicks(
                client,
                Some(Clicks {
                    copy_due: None,
                    ..clicks
                }),
            );
            self.click_copy(client, clicks.pane);
        }
        if pressed.is_none() {
            self.set_clicks(client, None);
        }
    }

    /// Makes every double or triple click's copy that is due.
    pub(crate) fn mouse_due(&mut self) {
        let now = self.now();
        for client in self.clients_due(now, |entry| entry.clicks?.copy_due) {
            let Some(clicks) = self.clients.get_mut(&client).and_then(|c| c.clicks.as_mut()) else {
                continue;
            };
            clicks.copy_due = None;
            let pane = clicks.pane;
            self.click_copy(client, pane);
        }
    }

    /// When the mouse next has something to do: the first double or triple
    /// click's copy that waits.
    pub(crate) fn mouse_deadline(&self) -> Option<Instant> {
        self.clients
            .values()
            .filter_map(|entry| entry.clicks?.copy_due)
            .min()
    }

    /// Copies what a double or triple click selected in `pane`, unless the
    /// pane is no longer on show to `client`.
    fn click_copy(&mut self, client: ClientId, pane: PaneId) {
        let shown = self
            .focus(client)
            .is_some_and(|focus| self.shown_rect(focus, pane).is_some());
        if shown {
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
    /// of the pane nearest `event`. The first drag puts the pane in copy
    /// mode if it is not in it and anchors the selection at the cell
    /// pressed. The grab ends if the pane is no longer on show, or if copy
    /// mode ended after the selection began.
    pub(super) fn drag_select(
        &mut self,
        client: ClientId,
        focus: Focus,
        mut selecting: Selecting,
        event: MouseEvent,
    ) {
        let pane = selecting.pane;
        let Some(rect) = self.shown_rect(focus, pane) else {
            self.set_grab(client, None);
            return;
        };
        if !selecting.started {
            self.ensure_copy_mode(client, pane);
            self.mouse_at(client, pane, selecting.from, AtCell::BeginSelection);
            selecting.started = true;
            self.set_grab(client, Some(Grab::Select(selecting)));
        }
        if !self.in_copy_mode(pane) {
            self.set_grab(client, None);
            return;
        }
        if let Some(cell) = within(rect, &event) {
            self.mouse_at(client, pane, cell, AtCell::Move);
        }
    }

    /// Copies what a drag selected, as `copy-selection-and-cancel`, once
    /// the button comes up. A press with no drag copies nothing, nor does a
    /// selection whose pane is no longer on show or no longer in copy mode.
    pub(super) fn release_select(&mut self, client: ClientId, focus: Focus, selecting: Selecting) {
        let pane = selecting.pane;
        let shown = self.shown_rect(focus, pane).is_some();
        if selecting.started && shown && self.in_copy_mode(pane) {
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
