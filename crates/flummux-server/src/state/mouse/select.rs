//! Selecting with the mouse: a left press that copy mode takes, the drag
//! that selects from it and the release that copies.

use super::within;
use crate::command::{Actor, Command, CommandError};
use crate::copy::{AtCell, CopyAction};
use crate::keys::{Button, MouseEvent};
use crate::layout::Rect;
use crate::model::{ClientId, Focus, Grab, PaneId, Selecting};
use crate::screen::MouseReport;
use crate::state::State;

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
            self.forward_mouse(client, focus, pane, event);
            return Some(Grab::Program(pane));
        }
        if button != Button::Left {
            return None;
        }
        let from = within(rect, &event)?;
        Some(Grab::Select(Selecting {
            pane,
            from,
            started: false,
        }))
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
            if !self.in_copy_mode(pane) {
                let enter = Command::EnterCopyMode {
                    pane,
                    page_up: false,
                    exit_at_bottom: false,
                };
                self.mouse_command(client, enter);
            }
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
