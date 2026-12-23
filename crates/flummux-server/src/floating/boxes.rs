//! Every box on one client's screen and those waiting for a place there, in
//! layers: which are up, which of them takes the keys, and what ends each.

use std::cmp::Reverse;
use std::collections::VecDeque;
use std::time::Instant;

use flummux_config::BoxPosition;
use flummux_protocol::TermModes;

use super::{
    ANSWER_GUARD, Body, BoxSize, Ending, Float, KeyRule, Layer, MAX_FLOATS, MessageLayer, Notice,
    QUESTION_GAP, QuietGuard, Screen, Scroll, SeenLines, Shown, Take, Typed, panel_for,
};
use crate::bindings::TableId;
use crate::floating::tree::Tree;
use crate::keys::{InputAction, Taker, encode_key};
use crate::render::Panel;

mod feed;

/// The most messages and warnings one client shows in boxes, together.
const MAX_NOTICES: usize = 8;
/// The most warnings that wait for one client's message line.
const MAX_WAITING: usize = 8;

/// Boxes that ended, and how each did.
pub(crate) type Ended = Vec<(Float, Ending)>;

/// A message that has no box, and so goes on the client's message line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unshown {
    /// The message.
    pub(crate) notice: Notice,
    /// The layer of the box it would have.
    pub(crate) layer: MessageLayer,
    /// The moment the line should go by itself, if it does.
    pub(crate) expiry: Option<Instant>,
    /// Which of the boxes and messages shown to the client it is, counting
    /// from 1: a newer one has a higher number.
    pub(crate) nth: u64,
}

/// What a client's screen no longer has room for.
#[derive(Debug, Default)]
pub(crate) struct Squeezed {
    /// The trees, questions and prompts, which ended [`Ending::CannotShow`].
    pub(crate) ended: Ended,
    /// Notices that no longer fit alone and warnings displaced by a shorter
    /// stack. The newest warning has first claim on the line.
    pub(crate) unshown: Vec<Unshown>,
}

/// One client's boxes. A layer shows one tree, question or prompt at a time
/// and keeps the rest waiting, so one waits only while another of its layer
/// is on screen. Messages and warnings never wait for a box: at most
/// [`MAX_NOTICES`] of them have one, sharing the space at each position.
#[derive(Debug, Default)]
pub(crate) struct Boxes {
    /// The boxes on screen, bottom layer first, each layer's oldest first.
    shown: Vec<Shown>,
    /// The trees, questions and prompts behind them, oldest first.
    waiting: VecDeque<Float>,
    /// The warnings that wait for the message line, the next to have it last.
    waiting_lines: Vec<Unshown>,
    /// How many boxes and messages the client has been shown, so that each
    /// has a number of its own.
    brought: u64,
    /// The pause in which the client's keys go nowhere, since a question that
    /// had them went without the person ending it.
    hush: Option<QuietGuard>,
    /// When the client may be shown a question again, once one on its screen
    /// ended without an answer.
    questions_from: Option<Instant>,
}

impl Boxes {
    /// Queues `float`, no message, showing it at once if its layer shows no
    /// other. A tree or a prompt is refused when there are [`MAX_FLOATS`] of
    /// them already, ending [`Ending::Displaced`]: none of them is dropped
    /// unanswered for it.
    pub(crate) fn open(
        &mut self,
        float: Float,
        screen: impl Into<Screen>,
        position: BoxPosition,
        now: Instant,
    ) -> Ended {
        if float.layer.is_bounded() && self.len() >= MAX_FLOATS {
            return vec![(float, Ending::Displaced)];
        }
        self.waiting.push_back(float);
        self.bring_forward(screen.into(), position, now)
    }

    /// Shows `notice` in a box in `layer`, on `screen` from `now`, and gives
    /// back what must go on the line instead: `notice` itself when its box
    /// does not fit, or when it is no warning and warnings leave it no room.
    /// Past [`MAX_NOTICES`] the oldest message's box makes room, or for a
    /// warning, failing that the oldest warning's.
    pub(crate) fn show_message(
        &mut self,
        notice: Notice,
        layer: MessageLayer,
        screen: impl Into<Screen>,
        now: Instant,
    ) -> Vec<Unshown> {
        let screen = screen.into();
        let float = Float::message(notice.clone(), layer);
        // A message has a position of its own, so this one is not used.
        let Some(panel) = panel_for(&float, screen, BoxPosition::Center) else {
            return vec![self.on_the_line(notice, layer, now)];
        };
        let up = self.new_shown(float, panel, now);
        let nth = up.nth;
        let at = self.insert(up);
        let rows = feed::layout(&self.shown, screen);
        if !rows.iter().any(|&(number, _)| number == nth) {
            let expiry = self.shown.remove(at).due;
            return vec![Unshown {
                notice,
                layer,
                expiry,
                nth,
            }];
        }
        self.apply_rows(&rows);
        self.note_who_has_keys(now);
        Vec::new()
    }

    /// Closes gaps after removals and returns warnings squeezed out by a resize.
    fn reflow(&mut self, screen: Screen) -> Vec<Unshown> {
        let rows = feed::layout(&self.shown, screen);
        self.apply_rows(&rows)
    }

    /// Moves retained panels in place so paint order and deadlines survive.
    fn apply_rows(&mut self, rows: &[(u64, u16)]) -> Vec<Unshown> {
        let displaced = self.shown.extract_if(.., |up| {
            if let Some(&(_, row)) = rows.iter().find(|&&(nth, _)| nth == up.nth) {
                up.panel.rect.row = row;
                false
            } else {
                up.float.layer.holds_messages()
            }
        });
        displaced
            .filter_map(|up| match up.float.body {
                Body::Message(notice) if up.float.layer == Layer::Warning => Some(Unshown {
                    notice,
                    layer: MessageLayer::Warning,
                    expiry: up.due,
                    nth: up.nth,
                }),
                _ => None,
            })
            .collect()
    }

    /// `notice`, first shown at `now`, for the line rather than a box in
    /// `layer`.
    pub(crate) fn on_the_line(
        &mut self,
        notice: Notice,
        layer: MessageLayer,
        now: Instant,
    ) -> Unshown {
        Unshown {
            expiry: notice.expiry(now),
            notice,
            layer,
            nth: self.number(),
        }
    }

    /// Keeps `warning`, which lost its box while the line was taken, until
    /// [`Boxes::next_waiting`] gives it. Past [`MAX_WAITING`] the one that
    /// would have the line last goes.
    pub(crate) fn wait_for_the_line(&mut self, warning: Unshown) {
        let at = self
            .waiting_lines
            .partition_point(|other| other.nth < warning.nth);
        self.waiting_lines.insert(at, warning);
        if self.waiting_lines.len() > MAX_WAITING {
            self.waiting_lines.remove(0);
        }
    }

    /// The newest warning waiting for the line, once it is free.
    pub(crate) fn next_waiting(&mut self) -> Option<Unshown> {
        self.waiting_lines.pop()
    }

    /// The topmost box that takes keys, if one does: the client's keys and
    /// pastes go to it.
    pub(crate) fn top_taking_keys(&self) -> Option<&Shown> {
        self.shown.iter().rfind(|up| takes_keys(up))
    }

    /// [`Boxes::top_taking_keys`], to change.
    pub(crate) fn top_taking_keys_mut(&mut self) -> Option<&mut Shown> {
        self.shown.iter_mut().rfind(|up| takes_keys(up))
    }

    /// Notes that the client was sent a frame with these boxes on it, for a
    /// question that has the keys, as [`Shown::note_drawn`] says. One that
    /// something covers may not be seen.
    pub(crate) fn note_drawn(&mut self) {
        if let Some(up) = self.top_taking_keys_mut() {
            up.note_drawn();
        }
    }

    /// The `nth` of the boxes and messages shown to the client, while it is
    /// on screen, whatever is over it.
    pub(crate) fn nth_mut(&mut self, nth: u64) -> Option<&mut Shown> {
        self.shown.iter_mut().find(|up| up.nth == nth)
    }

    /// The question on screen, if there is one, whatever is over it.
    pub(crate) fn shown_question_mut(&mut self) -> Option<&mut Shown> {
        let mut shown = self.shown.iter_mut();
        shown.find(|up| up.float.layer == Layer::Question)
    }

    /// The box a mouse event on the client's `col` and `row` is for, if any,
    /// and whether it may act on it: the topmost of those that take the mouse
    /// and are there. One that fills the window is everywhere but `on_bar`,
    /// the status bar's row; any other is only inside its frame. It may not
    /// act while a warning or a prompt is over it.
    pub(crate) fn box_at(&self, (col, row): (u16, u16), on_bar: bool) -> Option<(&Shown, bool)> {
        let at = self.shown.iter().rposition(|up| {
            up.float.mouse
                && match up.float.size {
                    BoxSize::Fill => !on_bar,
                    BoxSize::Fit => up.panel.rect.contains(col, row),
                }
        })?;
        let (upto, over) = self.shown.split_at(at + 1);
        let covers = |up: &Shown| up.float.layer >= Layer::Warning;
        Some((upto.last()?, !over.iter().any(covers)))
    }

    /// How the topmost box that takes keys takes them, if one does.
    pub(crate) fn taker(&self) -> Option<Taker> {
        let top = self.top_taking_keys()?;
        Some(Taker::Box {
            nth: top.nth,
            kind: top.float.keys.kind()?,
        })
    }

    /// What typing `action` does to the topmost box that takes keys when it
    /// takes a line of text, which it does at once. `None` when there is no
    /// such box or it takes no text.
    ///
    /// The mouse and host focus reports and pastes pass. A key of any table
    /// but the root one (after the prefix or a switch to a named table) is
    /// swallowed. Other keys are typed as the bytes the pane's modes give
    /// them: Enter answers, Escape, `C-c` and `C-g` cancel. The box is laid
    /// out again for the new text. Text that would leave the box no room on
    /// `screen` is swallowed and changes nothing, so that the box stays and
    /// the keys after it go on to it, not to what is under it.
    pub(crate) fn type_into(
        &mut self,
        action: &InputAction,
        modes: TermModes,
        screen: impl Into<Screen>,
        position: BoxPosition,
    ) -> Option<Take> {
        let shown = self.top_taking_keys_mut()?;
        let Body::Line { content, entry } = &shown.float.body else {
            return None;
        };
        let encoded;
        let bytes = match action {
            InputAction::Mouse(_) | InputAction::Focus(_) | InputAction::Paste { .. } => {
                return Some(Take::Pass);
            }
            InputAction::Key {
                key,
                table: TableId::ROOT,
            } => {
                encoded = encode_key(*key, modes);
                encoded.as_slice()
            }
            InputAction::Key { .. } => return Some(Take::Swallow),
            InputAction::Forward(bytes) => bytes.as_slice(),
        };
        let mut entry = entry.clone();
        let typed = entry.type_bytes(bytes);
        let content = content.with_body(entry.text());
        let float = Float {
            body: Body::Line { content, entry },
            ..shown.float.clone()
        };
        Some(match typed {
            Typed::Entered => {
                shown.float = float;
                Take::End(Ending::Entered)
            }
            Typed::Cancelled => Take::End(Ending::Dismissed),
            Typed::Unchanged => Take::Swallow,
            Typed::Changed => {
                if let Some(panel) = panel_for(&float, screen.into(), position) {
                    shown.float = float;
                    shown.panel = panel;
                }
                Take::Swallow
            }
        })
    }

    /// Ends the topmost box that takes keys as `ending`, and shows the next
    /// of its layer.
    pub(crate) fn end(
        &mut self,
        ending: Ending,
        screen: impl Into<Screen>,
        position: BoxPosition,
        now: Instant,
    ) -> Ended {
        let Some(top) = self.shown.iter().rposition(takes_keys) else {
            return Ended::new();
        };
        let gone = vec![(self.shown.remove(top), ending)];
        self.after_removal(gone, screen.into(), position, now)
    }

    /// Ends every box on screen whose time is up at `now`, and shows the next
    /// of each one's layer, whose time starts now.
    pub(crate) fn expire(
        &mut self,
        screen: impl Into<Screen>,
        position: BoxPosition,
        now: Instant,
    ) -> Ended {
        let is_due = |up: &mut Shown| up.due.is_some_and(|due| due <= now);
        let due = self.shown.extract_if(.., is_due);
        let gone = due.map(|up| (up, Ending::TimedOut)).collect();
        self.after_removal(gone, screen.into(), position, now)
    }

    /// Lays every box on screen out again on `screen`, a message at its own
    /// position and the others at `position`, one of which has changed. Those
    /// that no longer fit go, and the time of the others carries on.
    pub(crate) fn resize(
        &mut self,
        screen: impl Into<Screen>,
        position: BoxPosition,
        now: Instant,
    ) -> Squeezed {
        let screen = screen.into();
        let mut unshown = Vec::new();
        let mut gone = Vec::new();
        for mut up in std::mem::take(&mut self.shown) {
            if up.lay_out_on(screen, position) {
                self.shown.push(up);
            } else if let Some(layer) = up.float.layer.of_messages()
                && let Body::Message(notice) = up.float.body
            {
                unshown.push(Unshown {
                    notice,
                    layer,
                    expiry: up.due,
                    nth: up.nth,
                });
            } else {
                gone.push((up, Ending::CannotShow));
            }
        }
        unshown.extend(self.reflow(screen));
        unshown
            .sort_unstable_by_key(|lost| (lost.layer == MessageLayer::Message, Reverse(lost.nth)));
        let mut ended = self.leave(gone, now);
        ended.extend(self.bring_forward(screen, position, now));
        Squeezed { ended, unshown }
    }

    /// Ends the first box `wanted` picks, those on screen before those
    /// waiting, as [`Ending::Withdrawn`]. When it was on screen the next of
    /// its layer is shown.
    pub(crate) fn withdraw(
        &mut self,
        wanted: impl Fn(&Float) -> bool,
        screen: impl Into<Screen>,
        position: BoxPosition,
        now: Instant,
    ) -> Ended {
        if let Some(at) = self.shown.iter().rposition(|up| wanted(&up.float)) {
            let gone = vec![(self.shown.remove(at), Ending::Withdrawn)];
            return self.after_removal(gone, screen.into(), position, now);
        }
        let mut ended = Ended::new();
        if let Some(at) = self.waiting.iter().position(wanted) {
            let float = self.waiting.remove(at);
            ended.extend(float.map(|float| (float, Ending::Withdrawn)));
        }
        ended.extend(self.bring_forward(screen.into(), position, now));
        ended
    }

    fn after_removal(
        &mut self,
        gone: Vec<(Shown, Ending)>,
        screen: Screen,
        position: BoxPosition,
        now: Instant,
    ) -> Ended {
        if gone.iter().any(|(up, _)| up.float.layer.holds_messages()) {
            self.reflow(screen);
        }
        let mut ended = self.leave(gone, now);
        ended.extend(self.bring_forward(screen, position, now));
        ended
    }

    /// Ends every box, those on screen first, topmost first, as
    /// [`Ending::Gone`], and forgets the warnings that wait for the line and
    /// the pause after a question.
    pub(crate) fn close_all(&mut self, now: Instant) -> Ended {
        self.waiting_lines.clear();
        let shown = self.shown.drain(..).rev();
        let gone = shown.map(|up| (up, Ending::Gone)).collect();
        let mut ended = self.leave(gone, now);
        self.hush = None;
        let waiting = self.waiting.drain(..);
        ended.extend(waiting.map(|float| (float, Ending::Gone)));
        ended
    }

    /// Takes down every message's box that has no time limit, no warning's,
    /// and says whether there was one.
    pub(crate) fn close_untimed(&mut self, screen: Screen) -> bool {
        let before = self.shown.len();
        self.shown
            .retain(|up| up.float.layer != Layer::Message || up.due.is_some());
        if self.shown.len() == before {
            return false;
        }
        self.reflow(screen);
        true
    }

    /// The boxes to draw, each with its layer, bottom layer first.
    pub(crate) fn panels(&self) -> impl Iterator<Item = (Layer, &Panel)> {
        self.shown.iter().map(|up| (up.float.layer, &up.panel))
    }

    /// The box on screen that is a tree, if one is, whatever is over it.
    pub(crate) fn shown_tree(&self) -> Option<&Shown> {
        self.shown.iter().find(|up| up.float.tree().is_some())
    }

    /// Whether a tree is on screen, whatever is over it.
    pub(crate) fn shows_tree(&self) -> bool {
        self.shown_tree().is_some()
    }

    /// The tree on screen, if there is one, whatever is over it.
    pub(crate) fn shown_tree_mut(&mut self) -> Option<&mut Tree> {
        self.shown
            .iter_mut()
            .find_map(|up| match &mut up.float.body {
                Body::Tree { tree, .. } => Some(&mut **tree),
                Body::Text(_) | Body::Line { .. } | Body::Message(_) | Body::Question { .. } => {
                    None
                }
            })
    }

    /// Whether the tree on screen does nothing with a key typed `at`: one
    /// typed less than [`ANSWER_GUARD`] after a prompt or a question over the
    /// tree went.
    pub(crate) fn tree_is_paused(&self, at: Instant) -> bool {
        self.shown_tree()
            .and_then(|up| up.paused_until)
            .is_some_and(|until| at < until)
    }

    /// What is left of `gone`, the boxes that just left the screen, each with
    /// how it ended. If a prompt or a question is among them, the tree on
    /// screen, if there is one, does nothing with keys for [`ANSWER_GUARD`]
    /// from `now`. If a question that had the keys is, and the person did not
    /// end it, [`Boxes::hushes`] holds until they have paused. If one that was
    /// not answered is, [`Boxes::questions_from`] says when the next may show.
    fn leave(&mut self, gone: Vec<(Shown, Ending)>, now: Instant) -> Ended {
        let asks = |up: &Shown| matches!(up.float.layer, Layer::Prompt | Layer::Question);
        if gone.iter().any(|(up, _)| asks(up))
            && let Some(up) = self.shown.iter_mut().find(|up| up.float.tree().is_some())
        {
            up.paused_until = Some(now + ANSWER_GUARD);
        }
        let went_by_itself = |(up, ending): &(Shown, Ending)| {
            up.float.layer == Layer::Question
                && up.has_keys
                && !matches!(ending, Ending::Chosen(_) | Ending::Dismissed)
        };
        if gone.iter().any(went_by_itself) {
            self.hush = Some(QuietGuard::new(now));
        }
        let unanswered = |(up, ending): &(Shown, Ending)| {
            up.float.layer == Layer::Question && !matches!(ending, Ending::Chosen(_))
        };
        if gone.iter().any(unanswered) {
            self.questions_from = Some(now + QUESTION_GAP);
        }
        gone.into_iter()
            .map(|(up, ending)| (up.float, ending))
            .collect()
    }

    /// When the client may be shown a question again: [`QUESTION_GAP`] after
    /// one on its screen last ended without an answer; `None` if none has.
    /// Closing every box does not change that, so a client that detaches and
    /// attaches again waits as long.
    pub(crate) fn questions_from(&self) -> Option<Instant> {
        self.questions_from
    }

    /// Whether what the client types at `at` goes nowhere: a question that
    /// had the keys went without the person ending it, they have not paused
    /// for [`ANSWER_GUARD`] since, and no box but a tree takes the keys.
    pub(crate) fn hushes(&self, at: Instant) -> bool {
        let tree_or_none = |up: &Shown| up.float.tree().is_some();
        self.hush.is_some_and(|hush| !hush.has_passed(at))
            && self.top_taking_keys().is_none_or(tree_or_none)
    }

    /// Notes that the person typed at each of `times`. That starts the pause
    /// of the box that had the keys again, as [`Shown::note_typed`] says, and
    /// the one [`Boxes::hushes`] tells of, unless a question or a prompt had
    /// the keys, which has rules of its own.
    pub(crate) fn note_typed(&mut self, times: &[Instant]) {
        let mut asks = false;
        if let Some(up) = self.top_taking_keys_mut() {
            up.note_typed(times);
            asks = matches!(up.float.layer, Layer::Question | Layer::Prompt);
        }
        if !asks && let Some(hush) = &mut self.hush {
            for &at in times {
                hush.lets(at);
            }
        }
    }

    /// When the first box on screen to go by itself does, if one does.
    pub(crate) fn due(&self) -> Option<Instant> {
        self.shown.iter().filter_map(|up| up.due).min()
    }

    /// How many trees and prompts there are, counting those on screen.
    fn len(&self) -> usize {
        let shown = self.shown.iter().map(|up| &up.float);
        let all = shown.chain(&self.waiting);
        all.filter(|float| float.layer.is_bounded()).count()
    }

    /// The number of the box or message the client is shown next.
    fn number(&mut self) -> u64 {
        self.brought += 1;
        self.brought
    }

    /// Shows the oldest waiting box of each layer that shows none, laid out
    /// on `screen` at `position`; one that cannot be laid out ends as
    /// [`Ending::CannotShow`] and the next is tried.
    fn bring_forward(&mut self, screen: Screen, position: BoxPosition, now: Instant) -> Ended {
        let mut ended = Ended::new();
        for float in std::mem::take(&mut self.waiting) {
            if self.shown.iter().any(|up| up.float.layer == float.layer) {
                self.waiting.push_back(float);
            } else if let Some(panel) = panel_for(&float, screen, position) {
                let up = self.new_shown(float, panel, now);
                self.insert(up);
            } else {
                ended.push((float, Ending::CannotShow));
            }
        }
        self.note_who_has_keys(now);
        ended
    }

    /// Inserts a box above the others in its layer, returning its paint index.
    fn insert(&mut self, up: Shown) -> usize {
        let at = self
            .shown
            .partition_point(|other| other.float.layer <= up.float.layer);
        self.shown.insert(at, up);
        at
    }

    fn new_shown(&mut self, float: Float, panel: Panel, now: Instant) -> Shown {
        Shown {
            nth: self.number(),
            due: float.lasts.map(|lasts| now + lasts),
            float,
            panel,
            scroll: Scroll::default(),
            since: now,
            paused_until: None,
            quiet: QuietGuard::new(now),
            has_keys: false,
            seen: SeenLines::default(),
            summary: None,
        }
    }

    /// Notes which box is the topmost that takes keys at `now`. One that was
    /// not begins its pause then: what is typed was meant for the box that
    /// covered it.
    fn note_who_has_keys(&mut self, now: Instant) {
        let top = self.shown.iter().rposition(takes_keys);
        for (at, up) in self.shown.iter_mut().enumerate() {
            let has_keys = Some(at) == top;
            if has_keys && !up.has_keys {
                up.quiet = QuietGuard::new(now);
            }
            up.has_keys = has_keys;
        }
    }
}

/// Whether `up` takes keys.
fn takes_keys(up: &Shown) -> bool {
    up.float.keys != KeyRule::Nothing
}

/// What tests ask of a client's boxes.
#[cfg(test)]
impl Boxes {
    /// The question on screen, whatever is over it.
    pub(crate) fn shown_question(&self) -> Option<&Shown> {
        self.shown.iter().find(|up| up.question().is_some())
    }

    /// The topmost box on screen that is not a message.
    pub(crate) fn shown(&self) -> Option<&Shown> {
        let mut topmost = self.shown.iter().rev();
        topmost.find(|up| !up.float.layer.holds_messages())
    }

    /// Every box that is not a message, those on screen first, topmost first,
    /// then those waiting, oldest first.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &Float> {
        let shown = self.shown.iter().rev().map(|up| &up.float);
        shown
            .filter(|float| !float.layer.holds_messages())
            .chain(&self.waiting)
    }

    /// What each message's box says, in paint order.
    pub(crate) fn texts(&self) -> Vec<String> {
        let text = |up: &Shown| match &up.float.body {
            Body::Message(notice) => Some(notice.boxed.iter().map(|s| s.text.as_str()).collect()),
            _ => None,
        };
        self.shown.iter().filter_map(text).collect()
    }
}

#[cfg(test)]
mod tests;
