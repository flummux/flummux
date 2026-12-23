//! A question on a person's screen: what their keys, pastes and mouse do to
//! its box.

use std::ops::Range;
use std::time::Instant;

use flummux_config::BoxPosition;

use super::{Answer, Pressed, Question};
use crate::bindings::TableId;
use crate::floating::{Body, BoxMouse, Ending, ReadSoFar, Screen, Shown, Take, panel_for};
use crate::keys::InputAction;
use crate::render::Panel;

/// How many lines one notch of the wheel scrolls.
const WHEEL_LINES: i32 = 3;

/// How many lines of each option of a question, from its first on, the person
/// was shown, each after the one before it: lines scrolled past undrawn, or
/// reached from below, are not among them.
#[derive(Debug, Clone, Default)]
pub(in crate::floating) struct SeenLines(Vec<usize>);

impl SeenLines {
    /// How many of option `at`.
    fn of(&self, at: usize) -> usize {
        self.0.get(at).copied().unwrap_or(0)
    }
}

impl Shown {
    /// Notes that the client was sent a frame with this box on it as it is
    /// now, so that a question's options in view count as seen as far as they
    /// were shown, or its summary as seen to its end if that is in view.
    pub(in crate::floating) fn note_drawn(&mut self) {
        if self.note_summary_drawn() {
            return;
        }
        let view = self.view();
        self.seen = self.options_seen(|lines, seen| {
            if view.contains(&(lines.start + seen)) {
                view.end.min(lines.end) - lines.start
            } else {
                seen
            }
        });
    }

    /// Forgets what was seen of a question's options now that its lines are
    /// wrapped otherwise than in `before`, but for those seen to their end
    /// that fit in view, and shows a highlighted option that does not from
    /// its first line.
    pub(in crate::floating) fn forget_rewrapped(&mut self, before: &Panel) {
        let rows = self.rows_in_view();
        let mut old = (0..).map(|at| before.lines_of_row(at).map_or(0, |lines| lines.len()));
        self.seen = self.options_seen(|lines, seen| {
            let was_whole = old.next() == Some(seen);
            if was_whole && lines.len() <= rows {
                lines.len()
            } else {
                0
            }
        });
        self.start_tall_option();
    }

    /// What `now` makes of the lines of each option of a question and of how
    /// many of them were seen.
    fn options_seen(&self, mut now: impl FnMut(Range<usize>, usize) -> usize) -> SeenLines {
        let options = self.question().map_or(0, |question| question.choices.len());
        let seen = (0..options).map(|at| {
            let lines = self.panel.lines_of_row(at).unwrap_or_default();
            now(lines, self.seen.of(at))
        });
        SeenLines(seen.collect())
    }

    /// Whether the person was shown option `at` to its end.
    fn is_option_seen(&self, at: usize) -> bool {
        let lines = self.panel.lines_of_row(at);
        lines.is_none_or(|lines| self.seen.of(at) >= lines.len())
    }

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
    /// its read, so that no burst of typing can, and only once the person was
    /// shown all it answers with: until then it
    /// [goes on](Shown::go_on_to_answer) towards that instead. An answer to a
    /// question with several options is not sent but
    /// [shown once more](Shown::show_summary) from `now`, and the keys after
    /// that are [the summary's](Shown::press_summary).
    pub(crate) fn press_question(
        &mut self,
        action: &InputAction,
        read: ReadSoFar,
        now: Instant,
        screen: impl Into<Screen>,
        position: BoxPosition,
    ) -> Option<Take> {
        self.question()?;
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
        if self.shows_summary() {
            return Some(self.press_summary(*key, read.alone, now));
        }
        let Body::Question { question, .. } = &mut self.float.body else {
            return None;
        };
        let before = question.highlighted();
        let multiple = question.multiple;
        match question.press(*key) {
            Pressed::Dismiss => return Some(Take::End(Ending::Dismissed)),
            Pressed::Submit(answer) if read.alone => {
                let screen = screen.into();
                if !self.go_on_to_answer(&answer, screen, position) {
                    if !multiple {
                        return Some(Take::End(Ending::Chosen(answer)));
                    }
                    self.show_summary(answer, screen, position, now);
                }
            }
            Pressed::Scroll(views) => self.scroll_views(views),
            Pressed::Redraw => {
                self.lay_out_again(screen.into(), position);
                self.start_highlight_moved_from(before);
            }
            Pressed::Submit(_) | Pressed::Ignored => {}
        }
        Some(Take::Swallow)
    }

    /// Scrolls it down by `views` views, or up when they are negative.
    pub(super) fn scroll_views(&mut self, views: i32) {
        let rows = i32::try_from(self.rows_in_view()).unwrap_or(i32::MAX);
        self.scroll_by(views.saturating_mul(rows));
    }

    /// Gives `bytes` of a paste typed at `at`, which `starts` says hold its
    /// start bracket, to this box if it is a question. One that starts before
    /// the person has paused is dropped, all of it, and each part of it starts
    /// the pause again, as [`Shown::note_typed`] was told of it. A summary
    /// takes none.
    pub(crate) fn paste_into_question(
        &mut self,
        (bytes, starts): (&[u8], bool),
        at: Instant,
        screen: impl Into<Screen>,
        position: BoxPosition,
    ) {
        if self.shows_summary() {
            return;
        }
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
    /// on, but in a summary nothing. Nothing at all until the person has
    /// paused, which the mouse never delays.
    pub(crate) fn point_in_question(
        &mut self,
        input: BoxMouse,
        at: Instant,
        screen: impl Into<Screen>,
        position: BoxPosition,
    ) {
        if self.question().is_none() || !self.quiet.has_passed(at) {
            return;
        }
        match input {
            BoxMouse::Wheel { back: true } => self.scroll_by(-WHEEL_LINES),
            BoxMouse::Wheel { back: false } => self.scroll_by(WHEEL_LINES),
            BoxMouse::Press { .. } if self.shows_summary() => {}
            BoxMouse::Press { row } => {
                if let Some(row) = self.panel.row_of_line(self.scroll.top + row) {
                    self.highlight(row, screen.into(), position);
                }
            }
        }
    }

    /// Highlights row `row` of a question and brings it into view.
    fn highlight(&mut self, row: usize, screen: Screen, position: BoxPosition) {
        if let Body::Question { question, .. } = &mut self.float.body {
            let before = question.highlighted();
            question.highlight(row);
            self.lay_out_again(screen, position);
            self.start_highlight_moved_from(before);
        }
    }

    /// Goes one step on towards having shown the person all that `answer`
    /// holds, if anything is left of it, and says whether it did: to the
    /// first option of it not seen to its end, then on through that. Then the
    /// row highlighted must be in view, to its end if it is in `answer`.
    /// Drawn after each step, a question runs out of them.
    fn go_on_to_answer(&mut self, answer: &Answer, screen: Screen, position: BoxPosition) -> bool {
        let highlighted = self.question().and_then(Question::highlighted);
        let mut chosen = answer.chosen.iter().map(|&at| usize::from(at));
        let holds_highlighted = chosen.clone().any(|at| Some(at) == highlighted);
        match chosen.find(|&at| !self.is_option_seen(at)) {
            Some(unseen) if Some(unseen) != highlighted => {
                self.highlight(unseen, screen, position);
            }
            Some(_) => self.scroll_on_to_highlight_end(),
            None if self.highlight_is_in_view(holds_highlighted) => return false,
            None if holds_highlighted => self.scroll_on_to_highlight_end(),
            None => self.reveal_highlight(),
        }
        true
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
        if self.question().and_then(Question::highlighted) != before {
            self.start_tall_option();
        }
    }

    /// Shows the option highlighted from its start if it has more lines than
    /// fit.
    fn start_tall_option(&mut self) {
        if let Some(lines) = self.tall_option_lines() {
            self.scroll.top = lines.start;
            self.panel.scroll_to(self.scroll);
        }
    }

    /// Scrolls towards having the highlighted row in view: all of it or, for
    /// an option with more lines than fit, one view further down it but past
    /// no line not seen yet, from its start if the view begins outside it.
    fn scroll_on_to_highlight_end(&mut self) {
        let highlighted = self.question().and_then(Question::highlighted);
        let (Some(lines), Some(at)) = (self.tall_option_lines(), highlighted) else {
            self.reveal_highlight();
            return;
        };
        let view = self.view();
        self.scroll.top = if lines.contains(&view.start) {
            let unseen = lines.start + self.seen.of(at);
            view.end.min(unseen).min(lines.end - view.len())
        } else {
            lines.start
        };
        self.panel.scroll_to(self.scroll);
    }

    /// Whether a question's highlighted row is in view: any line of it or,
    /// `to_its_end`, all of them, or the last when they are more than fit.
    fn highlight_is_in_view(&self, to_its_end: bool) -> bool {
        let view = self.view();
        self.highlight_lines().is_none_or(|lines| {
            if !to_its_end && !self.question().is_some_and(Question::is_typing) {
                return lines.start < view.end && view.start < lines.end;
            }
            let ends_in_view = lines.end > view.start && lines.end <= view.end;
            ends_in_view && (lines.start >= view.start || lines.len() > view.len())
        })
    }

    /// The lines in view, the last not included.
    pub(super) fn view(&self) -> Range<usize> {
        self.scroll.top..self.scroll.top + self.rows_in_view()
    }
}
