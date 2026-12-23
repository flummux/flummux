//! A question on a person's screen: what their keys, pastes and mouse do to
//! its box.

use std::ops::Range;
use std::time::Instant;

use flummux_config::BoxPosition;

use super::{Pressed, Question};
use crate::bindings::TableId;
use crate::floating::{Body, BoxMouse, Ending, ReadSoFar, Screen, Shown, Take, panel_for};
use crate::keys::InputAction;

/// How many lines one notch of the wheel scrolls.
const WHEEL_LINES: i32 = 3;

impl Shown {
    /// Notes that the person typed at each of `times`, while this box had the
    /// keys: in a question's pause that starts it again
    /// ([`QuietGuard`](super::QuietGuard)), even where no action came of it,
    /// as of a prefix.
    pub(crate) fn note_typed(&mut self, times: &[Instant]) {
        for &at in times {
            self.quiet.lets(at);
        }
    }

    /// What `action` of `read` does to this box when it is a question; `None`
    /// when it is not one.
    ///
    /// The mouse, host focus reports and pastes pass, as they do for
    /// [`Boxes::type_into`](crate::floating::Boxes::type_into). It takes
    /// everything else, and acts on a key typed without the prefix once the
    /// person has paused ([`QuietGuard`](super::QuietGuard)), in a read with
    /// no paste. Enter answers it only when it is [alone](ReadSoFar::alone) in
    /// its read, so that no burst of typing can, and only once the highlighted
    /// row [is seen](Shown::highlight_is_seen), to which it scrolls first, a
    /// view at a time.
    pub(crate) fn press_question(
        &mut self,
        action: &InputAction,
        read: ReadSoFar,
        screen: impl Into<Screen>,
        position: BoxPosition,
    ) -> Option<Take> {
        let Body::Question { question, .. } = &mut self.float.body else {
            return None;
        };
        if !action.is_typed() || matches!(action, InputAction::Paste { .. }) {
            return Some(Take::Pass);
        }
        if !self.quiet.lets(read.at) || read.pasted {
            return Some(Take::Swallow);
        }
        let InputAction::Key {
            key,
            table: TableId::ROOT,
        } = action
        else {
            return Some(Take::Swallow);
        };
        let before = question.highlighted();
        match question.press(*key) {
            Pressed::Dismiss => return Some(Take::End(Ending::Dismissed)),
            Pressed::Submit(answer) if read.alone => {
                if self.highlight_is_seen() {
                    return Some(Take::End(Ending::Chosen(answer)));
                }
                self.scroll_on_to_highlight_end();
            }
            Pressed::Scroll(views) => {
                let rows = i32::try_from(self.rows_in_view()).unwrap_or(i32::MAX);
                self.scroll_by(views.saturating_mul(rows));
            }
            Pressed::Redraw => {
                self.lay_out_again(screen.into(), position);
                self.start_highlight_moved_from(before);
            }
            Pressed::Submit(_) | Pressed::Ignored => {}
        }
        Some(Take::Swallow)
    }

    /// Gives `bytes` of a paste typed at `at`, which `starts` says hold its
    /// start bracket, to this box if it is a question. One that starts before
    /// the person has paused is dropped, all of it, and each part of it starts
    /// the pause again, as [`Shown::note_typed`] was told of it.
    pub(crate) fn paste_into_question(
        &mut self,
        (bytes, starts): (&[u8], bool),
        at: Instant,
        screen: impl Into<Screen>,
        position: BoxPosition,
    ) {
        let Body::Question { question, .. } = &mut self.float.body else {
            return;
        };
        let goes_in = if starts {
            question.forget_paste();
            self.quiet.has_passed(at)
        } else {
            question.is_pasting()
        };
        if goes_in && question.paste(bytes) {
            self.lay_out_again(screen.into(), position);
        }
    }

    /// Does what `input`, the mouse in this box at `at`, asks if it is a
    /// question: the wheel scrolls it and a press highlights the row it is
    /// on. Nothing until the person has paused, which the mouse never delays.
    pub(crate) fn point_in_question(
        &mut self,
        input: BoxMouse,
        at: Instant,
        screen: impl Into<Screen>,
        position: BoxPosition,
    ) {
        let Body::Question { question, .. } = &mut self.float.body else {
            return;
        };
        if !self.quiet.has_passed(at) {
            return;
        }
        match input {
            BoxMouse::Wheel { back: true } => self.scroll_by(-WHEEL_LINES),
            BoxMouse::Wheel { back: false } => self.scroll_by(WHEEL_LINES),
            BoxMouse::Press { row } => {
                if let Some(row) = self.panel.row_of_line(self.scroll.top + row) {
                    let before = question.highlighted();
                    question.highlight(row);
                    self.lay_out_again(screen.into(), position);
                    self.start_highlight_moved_from(before);
                }
            }
        }
    }

    /// Lays it out again on `screen` at `position` for what changed in it.
    /// Were it not to fit, it would stay as it was laid out.
    fn lay_out_again(&mut self, screen: Screen, position: BoxPosition) {
        if let Some(panel) = panel_for(&self.float, screen, position) {
            self.lay_out_as(panel);
        }
    }

    /// The question it asks, if it is one.
    pub(in crate::floating) fn question(&self) -> Option<&Question> {
        match &self.float.body {
            Body::Question { question, .. } => Some(question),
            _ => None,
        }
    }

    /// The lines of a question's highlighted row, if it has one.
    fn highlight_lines(&self) -> Option<Range<usize>> {
        self.panel.lines_of_row(self.question()?.highlighted()?)
    }

    /// The lines of the option highlighted, if it has more than fit in view.
    fn tall_option_lines(&self) -> Option<Range<usize>> {
        let is_option = !self.question()?.is_typing();
        let lines = self.highlight_lines()?;
        (is_option && lines.len() > self.rows_in_view()).then_some(lines)
    }

    /// Scrolls a question no further than it takes to have its highlighted
    /// row, if it has one, in view: all of it or, of a text row with more
    /// lines than fit, the last ones, where text is typed. An option with
    /// more is shown from its start, unless some of it is in view already.
    pub(in crate::floating) fn reveal_highlight(&mut self) {
        let Some(lines) = self.highlight_lines() else {
            return;
        };
        let (total, rows) = (self.panel.lines(), self.rows_in_view());
        let top = self.scroll.top;
        if self.tall_option_lines().is_none() {
            self.scroll.reveal(lines.start, total, rows);
            self.scroll.reveal(lines.end.saturating_sub(1), total, rows);
        } else if top >= lines.end || top + rows <= lines.start {
            self.scroll.top = lines.start;
        }
        self.panel.scroll_to(self.scroll);
    }

    /// Shows an option with more lines than fit from its start if the
    /// highlight has just moved to it from `before`.
    fn start_highlight_moved_from(&mut self, before: Option<usize>) {
        let now = self.question().and_then(Question::highlighted);
        if let Some(lines) = self.tall_option_lines()
            && now != before
        {
            self.scroll.top = lines.start;
            self.panel.scroll_to(self.scroll);
        }
    }

    /// Scrolls towards having the highlighted row
    /// [seen](Shown::highlight_is_seen): to all of it or, for an option with
    /// more lines than fit, one view further down it, from its start if that
    /// is below.
    fn scroll_on_to_highlight_end(&mut self) {
        let Some(lines) = self.tall_option_lines() else {
            self.reveal_highlight();
            return;
        };
        let (top, rows) = (self.scroll.top, self.rows_in_view());
        self.scroll.top = if (lines.start..lines.end).contains(&top) {
            (top + rows).min(lines.end - rows)
        } else {
            lines.start
        };
        self.panel.scroll_to(self.scroll);
    }

    /// Whether all lines of a question's highlighted row are in view or, when
    /// they are more than fit, the last is.
    fn highlight_is_seen(&self) -> bool {
        let (top, rows) = (self.scroll.top, self.rows_in_view());
        self.highlight_lines().is_none_or(|lines| {
            let ends_in_view = (top + 1..=top + rows).contains(&lines.end);
            ends_in_view && (lines.start >= top || lines.len() > rows)
        })
    }
}
