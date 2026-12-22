//! Copy mode on a pane: entering it over a frozen copy of the pane's lines,
//! and running its commands.

use flummux_config::ModeKeys;

use super::State;
use crate::bindings::TableId;
use crate::buffers::MAX_BUFFER_BYTES;
use crate::command::{Actor, Command, CommandError, Outcome};
use crate::copy::{Acted, AfterCopy, AtCell, CopyAction, CopyMode, Ctx, Motion};
use crate::model::{ClientId, CopyRun, PaneId, SelectionRun, SessionId};

pub(super) use search::SEARCH_PROMPT;

#[cfg(test)]
mod keys_tests;
#[cfg(test)]
mod policy_tests;
mod search;
#[cfg(test)]
mod search_tests;
#[cfg(test)]
mod tests;

impl State {
    /// Runs a copy-mode command on `pane`, which [`Self::execute`] sends
    /// here. Any other command is not one and fails as
    /// [`CommandError::NotInCopyMode`].
    pub(super) fn execute_copy_mode(
        &mut self,
        actor: &Actor,
        pane: PaneId,
        cmd: &Command,
    ) -> Result<Outcome, CommandError> {
        match *cmd {
            Command::EnterCopyMode {
                page_up,
                exit_at_bottom,
                ..
            } => self.enter_copy_mode(pane, page_up, exit_at_bottom),
            Command::CopyModeAction {
                action,
                count,
                clipboard,
                ..
            } => self.copy_mode_action(actor, pane, action, count, clipboard),
            Command::CopyModeAt { col, row, then, .. } => self.copy_mode_at(pane, col, row, then),
            Command::CopyModeSearch {
                ref search, count, ..
            } => self.copy_mode_search(actor, pane, search, count),
            _ => Err(CommandError::NotInCopyMode(pane)),
        }
    }

    /// Puts `pane` in copy mode over a copy of its history and screen,
    /// starting where its view was scrolled to and leaving the live view at
    /// the bottom. A pane already in copy mode keeps its copy. With
    /// `page_up`, the view then moves a page up; with `exit_at_bottom`, a
    /// new copy mode ends when its view is scrolled back to the bottom.
    fn enter_copy_mode(
        &mut self,
        pane: PaneId,
        page_up: bool,
        exit_at_bottom: bool,
    ) -> Result<Outcome, CommandError> {
        let (session, target) = self.pane_in_session_mut(pane)?;
        let rows = target.size.rows;
        let mut copy = if let Some(copy) = target.copy.take() {
            copy
        } else {
            let offset = target.screen.scroll_position().0;
            let lines = target.screen.freeze();
            target.screen.reset_scroll();
            target.copy_run.0 += 1;
            Box::new(CopyMode::new(lines, offset, rows, exit_at_bottom))
        };
        if page_up {
            copy.motion(Motion::PageUp, &self.copy_ctx(rows));
        }
        self.restore_copy(pane, copy);
        self.mark_dirty(session);
        Ok(Outcome::CopyModeEntered)
    }

    /// Runs the copy-mode command `action` on `pane` as `actor`, a movement
    /// `count` times. A copy writes a paste buffer as `set-buffer` does,
    /// and its clipboard goes to `clipboard`; only a copy that did not fail
    /// clears the selection or ends copy mode after it.
    ///
    /// # Errors
    ///
    /// [`CommandError::NotInCopyMode`] when `pane` is not in copy mode, and
    /// what writing the buffer fails with, such as a copy that is too
    /// large.
    fn copy_mode_action(
        &mut self,
        actor: &Actor,
        pane: PaneId,
        action: CopyAction,
        count: u32,
        clipboard: Option<ClientId>,
    ) -> Result<Outcome, CommandError> {
        let (session, rows, mut copy) = self.take_copy(pane)?;
        let acted = copy.act(action, count, &self.copy_ctx(rows), MAX_BUFFER_BYTES);
        let result = self.finish_act(actor, &mut copy, acted, clipboard);
        let left = matches!(result, Ok(Outcome::CopyModeActed { left: true, .. }));
        if !left {
            self.restore_copy(pane, copy);
        }
        self.mark_dirty(session);
        result
    }

    /// Moves `pane`'s copy-mode cursor to column `col`, row `row` of its
    /// view, then does what `then` says there.
    ///
    /// # Errors
    ///
    /// [`CommandError::NotInCopyMode`] when `pane` is not in copy mode.
    fn copy_mode_at(
        &mut self,
        pane: PaneId,
        col: u16,
        row: u16,
        then: AtCell,
    ) -> Result<Outcome, CommandError> {
        self.with_copy(pane, |copy, ctx| {
            copy.act_at(copy.pos_at(col, row, ctx.rows), then, ctx);
        })?;
        Ok(acted_outcome(None, false, false))
    }

    /// Runs `step` on `pane`'s copy mode with what a step needs, then puts
    /// the copy back and marks the pane's session for redrawing.
    ///
    /// # Errors
    ///
    /// [`CommandError::NotInCopyMode`] when `pane` is not in copy mode.
    pub(super) fn with_copy<T>(
        &mut self,
        pane: PaneId,
        step: impl FnOnce(&mut CopyMode, &Ctx<'_>) -> T,
    ) -> Result<T, CommandError> {
        let (session, rows, mut copy) = self.take_copy(pane)?;
        let result = step(&mut copy, &self.copy_ctx(rows));
        self.restore_copy(pane, copy);
        self.mark_dirty(session);
        Ok(result)
    }

    /// Takes `pane`'s copy mode out of the pane, with the pane's session
    /// and its number of rows, for a step to run on and put back.
    ///
    /// # Errors
    ///
    /// [`CommandError::NotInCopyMode`] when `pane` is not in copy mode.
    fn take_copy(&mut self, pane: PaneId) -> Result<(SessionId, u16, Box<CopyMode>), CommandError> {
        let (session, target) = self.pane_in_session_mut(pane)?;
        let copy = target
            .copy
            .take()
            .ok_or(CommandError::NotInCopyMode(pane))?;
        Ok((session, target.size.rows, copy))
    }

    /// What `acted` comes to: for a copy, the buffer written with its text
    /// and then what follows it.
    fn finish_act(
        &mut self,
        actor: &Actor,
        copy: &mut CopyMode,
        acted: Acted,
        clipboard: Option<ClientId>,
    ) -> Result<Outcome, CommandError> {
        let (text, append, then) = match acted {
            Acted::Stayed => return Ok(acted_outcome(None, false, false)),
            Acted::Left => return Ok(acted_outcome(None, false, true)),
            Acted::Copied { text, append, then } => (text, append, then),
        };
        let (buffer, sent) =
            match self.execute_buffer(actor, Command::copy(clipboard, text, append))? {
                Outcome::BufferSet { name, clipboard } => (name, clipboard),
                _ => (None, false),
            };
        match then {
            AfterCopy::Clear => copy.clear_selection(),
            AfterCopy::Keep | AfterCopy::Cancel => {}
        }
        Ok(acted_outcome(buffer, sent, then == AfterCopy::Cancel))
    }

    /// Scrolls `pane`'s copy view `lines` back (negative: forward); `None`
    /// when the pane is not in copy mode. A copy mode entered with `-e`
    /// ends when scrolling forward brings its view to the bottom.
    pub(super) fn scroll_copy_view(
        &mut self,
        pane: PaneId,
        lines: i32,
    ) -> Option<Result<Outcome, CommandError>> {
        let (session, target) = self.pane_in_session_mut(pane).ok()?;
        let rows = target.size.rows;
        let mut copy = target.copy.take()?;
        copy.scroll_view(i64::from(lines), &self.copy_ctx(rows));
        if lines >= 0 || !copy.exit_at_bottom() || !copy.at_bottom(rows) {
            self.restore_copy(pane, copy);
        }
        self.mark_dirty(session);
        Some(Ok(Outcome::PaneScrolled))
    }

    /// The table `client`'s keys typed without the prefix are looked up in:
    /// copy mode's table for `mode-keys` while the client's focused pane is
    /// in copy mode, and the root table otherwise. While a floating box, a
    /// message box that takes input or the pane numbers are on the client's
    /// screen it is the root table, as everywhere else: they take keys
    /// before any binding, and a copy-mode table would drop the keys it does
    /// not bind before they saw them.
    pub(crate) fn base_table(&self, client: ClientId) -> TableId {
        let focus = self.focus(client);
        let covered = self.clients.get(&client).is_some_and(|entry| {
            entry.floats.shown().is_some()
                || entry.notices.taker().is_some()
                || entry
                    .picker
                    .is_some_and(|picker| focus.is_some_and(|f| f.window == picker.window))
        });
        let in_copy_mode = !covered && focus.is_some_and(|focus| self.in_copy_mode(focus.pane));
        match (in_copy_mode, self.config.copy.keys) {
            (false, _) => TableId::ROOT,
            (true, ModeKeys::Emacs) => TableId::COPY_MODE,
            (true, ModeKeys::Vi) => TableId::COPY_MODE_VI,
        }
    }

    /// Whether `pane` is in copy mode.
    pub(super) fn in_copy_mode(&self, pane: PaneId) -> bool {
        self.copy_run(pane).is_some()
    }

    /// `pane`'s current stay in copy mode; `None` when it is not in it.
    pub(super) fn copy_run(&self, pane: PaneId) -> Option<CopyRun> {
        self.locate(pane)
            .and_then(|loc| self.window(loc)?.panes.get(&pane))
            .filter(|target| target.copy.is_some())
            .map(|target| target.copy_run)
    }

    /// `pane`'s current selection, or its place while it has none; `None`
    /// when it is not in copy mode.
    pub(super) fn selection_run(&self, pane: PaneId) -> Option<SelectionRun> {
        let target = self
            .locate(pane)
            .and_then(|loc| self.window(loc)?.panes.get(&pane))?;
        let copy = target.copy.as_ref()?;
        Some(SelectionRun {
            copy: target.copy_run,
            selection: copy.selections(),
        })
    }

    /// Puts `copy` back as `pane`'s copy mode, if the pane is still there.
    fn restore_copy(&mut self, pane: PaneId, copy: Box<CopyMode>) {
        if let Some(target) = self.pane_mut(pane) {
            target.copy = Some(copy);
        }
    }

    /// What a copy-mode step on a pane of `rows` rows needs from the
    /// configuration.
    fn copy_ctx(&self, rows: u16) -> Ctx<'_> {
        Ctx {
            rows,
            keys: self.config.copy.keys,
            separators: &self.config.copy.separators,
        }
    }
}

fn acted_outcome(buffer: Option<String>, clipboard: bool, left: bool) -> Outcome {
    Outcome::CopyModeActed {
        buffer,
        clipboard,
        left,
    }
}
