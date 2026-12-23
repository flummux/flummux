//! The answer to a question with several options, shown to the person once more
//! in the question's box before it is sent.

use std::mem::replace;
use std::time::Instant;

use flummux_config::BoxPosition;

use super::{Answer, QuietGuard, SeenLines};
use crate::floating::{Body, Ending, Screen, Scroll, Shown, Take, panel_for};
use crate::keys::{Key, KeyCode, Mods};
use crate::render::{Panel, lay_out_summary};

/// What a question's box shows while the person looks at their answer.
#[derive(Debug, Clone)]
pub(in crate::floating) struct Summary {
    /// The answer Enter sends.
    answer: Answer,
    /// The question as it was left, which Escape goes back to.
    behind: View,
    /// Whether the client was sent a frame with the summary's last line in
    /// view.
    seen_to_end: bool,
}

/// How a box is laid out and scrolled, and what was seen of it.
#[derive(Debug, Clone)]
struct View {
    /// Its layout.
    panel: Panel,
    /// How far down it is.
    scroll: Scroll,
    /// What the person has seen of a question's options.
    seen: SeenLines,
}

impl Shown {
    /// Whether it shows a summary in place of its question.
    pub(crate) fn shows_summary(&self) -> bool {
        self.summary.is_some()
    }

    /// Shows the summary of `answer` from `now`, which begins its pause, in
    /// place of its question. Were it not to fit, the question would stay.
    pub(super) fn show_summary(
        &mut self,
        answer: Answer,
        screen: Screen,
        position: BoxPosition,
        now: Instant,
    ) {
        let Some(panel) = self.summary_panel(&answer, screen, position) else {
            return;
        };
        if let Body::Question { question, .. } = &mut self.float.body {
            question.forget_paste();
        }
        let behind = self.swap_view(View {
            panel,
            scroll: Scroll::default(),
            seen: SeenLines::default(),
        });
        self.summary = Some(Box::new(Summary {
            answer,
            behind,
            seen_to_end: false,
        }));
        self.quiet = QuietGuard::new(now);
    }

    /// Acts at `now` on `key`, typed without the prefix after the pause, on a
    /// summary: Enter, `alone` in its read, sends the answer once the end of
    /// the summary was in view. Until then it scrolls towards that and begins
    /// the pause again, so that no Enter typed right after it sends what has
    /// only just come into view. Escape, `C-c` and `C-g` go back to the
    /// question, and the page keys scroll. No other key does anything.
    pub(super) fn press_summary(&mut self, key: Key, alone: bool, now: Instant) -> Take {
        if key.mods != Mods::default() {
            return Take::Swallow;
        }
        match key.code {
            KeyCode::Escape | KeyCode::Char('\x03' | '\x07') => {
                if let Some(summary) = self.summary.take() {
                    self.swap_view(summary.behind);
                }
            }
            KeyCode::Char('\r' | '\n') if alone => match &self.summary {
                Some(summary) if summary.seen_to_end => {
                    return Take::End(Ending::Chosen(summary.answer.clone()));
                }
                _ => {
                    self.scroll_views(1);
                    self.quiet = QuietGuard::new(now);
                }
            },
            KeyCode::PageUp => self.scroll_views(-1),
            KeyCode::PageDown => self.scroll_views(1),
            _ => {}
        }
        Take::Swallow
    }

    /// Notes that the client was sent a frame with the summary on it as it is
    /// now, if one shows, and says whether one does.
    pub(super) fn note_summary_drawn(&mut self) -> bool {
        let at_end = self.view().end >= self.panel.lines();
        if let Some(summary) = &mut self.summary {
            summary.seen_to_end |= at_end;
        }
        self.shows_summary()
    }

    /// Lays it out on `screen` at `position`, and with a summary the question
    /// behind it too, and says whether it fits; it is unchanged if not. A
    /// summary whose lines are others for it must be seen to its end again.
    pub(in crate::floating) fn lay_out_on(
        &mut self,
        screen: Screen,
        position: BoxPosition,
    ) -> bool {
        let Some(panel) = panel_for(&self.float, screen, position) else {
            return false;
        };
        let Some(mut summary) = self.summary.take() else {
            self.lay_out_as(panel);
            return true;
        };
        let Some(over) = self.summary_panel(&summary.answer, screen, position) else {
            self.summary = Some(summary);
            return false;
        };
        let mut view = self.swap_view(summary.behind);
        self.lay_out_as(panel);
        summary.seen_to_end &= view.panel.body_size().cols == over.body_size().cols;
        view.panel = over;
        summary.behind = self.swap_view(view);
        self.summary = Some(summary);
        self.scroll_by(0);
        true
    }

    /// The summary of `answer` laid out on `screen` as [`panel_for`] lays the
    /// question out; `None` when it does not fit.
    fn summary_panel(
        &self,
        answer: &Answer,
        screen: Screen,
        position: BoxPosition,
    ) -> Option<Panel> {
        let Body::Question { asker, question } = &self.float.body else {
            return None;
        };
        let lay_out = |position| lay_out_summary(asker, question, answer, screen, position);
        lay_out(position).or_else(|| lay_out(BoxPosition::Center))
    }

    /// Shows `view`, and gives back the one it takes the place of.
    fn swap_view(&mut self, view: View) -> View {
        View {
            panel: replace(&mut self.panel, view.panel),
            scroll: replace(&mut self.scroll, view.scroll),
            seen: replace(&mut self.seen, view.seen),
        }
    }
}
