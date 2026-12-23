//! Every box on one client's screen and those waiting for a place there, in
//! layers: which are up, which of them takes the keys, and what ends each.

use std::collections::VecDeque;
use std::time::Instant;

use flummux_config::BoxPosition;
use flummux_protocol::TermModes;

use super::{
    ANSWER_GUARD, Body, Ending, Float, KeyRule, Layer, MAX_FLOATS, MessageLayer, Notice, Screen,
    Scroll, Shown, Take, Typed, panel_for,
};
use crate::bindings::TableId;
use crate::floating::tree::Tree;
use crate::keys::{InputAction, Taker, encode_key};
use crate::render::Panel;

/// The most messages and warnings one client shows in boxes, together.
const MAX_NOTICES: usize = 1;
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
    /// The trees and prompts, which ended [`Ending::CannotShow`].
    pub(crate) ended: Ended,
    /// The messages and warnings, which keep what is left of their time.
    pub(crate) unshown: Vec<Unshown>,
}

/// One client's boxes. A layer shows one tree or prompt at a time and keeps
/// the rest waiting, so one waits only while another of its layer is on
/// screen. Messages and warnings never wait for a box: at most
/// [`MAX_NOTICES`] of them have one, and the others go on the message line.
#[derive(Debug, Default)]
pub(crate) struct Boxes {
    /// The boxes on screen, bottom layer first, each layer's oldest first.
    shown: Vec<Shown>,
    /// The trees and prompts behind them, oldest first.
    waiting: VecDeque<Float>,
    /// The warnings that wait for the message line, the next to have it last.
    waiting_lines: Vec<Unshown>,
    /// How many boxes and messages the client has been shown, so that each
    /// has a number of its own.
    brought: u64,
}

impl Boxes {
    /// Queues `float`, a tree or a prompt, showing it at once if its layer
    /// shows no other. When there are [`MAX_FLOATS`] already it is refused,
    /// ending [`Ending::Displaced`]: none of them is dropped unanswered for
    /// it.
    pub(crate) fn open(
        &mut self,
        float: Float,
        screen: impl Into<Screen>,
        position: BoxPosition,
        now: Instant,
    ) -> Ended {
        if self.len() >= MAX_FLOATS {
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
        let float = Float::message(notice.clone(), layer);
        // A message has a position of its own, so this one is not used.
        let Some(panel) = panel_for(&float, screen.into(), BoxPosition::Center) else {
            return vec![self.on_the_line(notice, layer, now)];
        };
        let messages = self
            .shown
            .iter()
            .filter(|up| up.float.layer.holds_messages());
        if messages.count() >= MAX_NOTICES {
            let oldest = |layer| self.shown.iter().position(|up| up.float.layer == layer);
            let message = oldest(Layer::Message);
            let replaced = match layer {
                MessageLayer::Message => message,
                MessageLayer::Warning => message.or_else(|| oldest(Layer::Warning)),
            };
            let Some(replaced) = replaced else {
                return vec![self.on_the_line(notice, layer, now)];
            };
            self.shown.remove(replaced);
        }
        self.put_up(float, panel, now);
        Vec::new()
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
        if self.waiting_lines.len() >= MAX_WAITING {
            self.waiting_lines.remove(0);
        }
        self.waiting_lines.push(warning);
    }

    /// The warning that has the line next, once it is free: the last to have
    /// lost its box.
    pub(crate) fn next_waiting(&mut self) -> Option<Unshown> {
        self.waiting_lines.pop()
    }

    /// The topmost box that takes keys, if one does: the client's keys and
    /// pastes go to it.
    pub(crate) fn top_taking_keys(&self) -> Option<&Shown> {
        self.shown.iter().rfind(|up| takes_keys(up))
    }

    /// The topmost box that takes the mouse, if one does.
    pub(crate) fn top_taking_mouse(&self) -> Option<&Shown> {
        self.shown.iter().rfind(|up| up.float.mouse)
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
        let shown = self.shown.iter_mut().rfind(|up| takes_keys(up))?;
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
        let mut ended = vec![(self.shown.remove(top).float, ending)];
        self.pause_tree(&ended, now);
        ended.extend(self.bring_forward(screen.into(), position, now));
        ended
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
        let mut ended: Ended = due.map(|up| (up.float, Ending::TimedOut)).collect();
        self.pause_tree(&ended, now);
        ended.extend(self.bring_forward(screen.into(), position, now));
        ended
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
        let mut squeezed = Squeezed::default();
        for mut up in std::mem::take(&mut self.shown) {
            if let Some(panel) = panel_for(&up.float, screen, position) {
                up.lay_out_as(panel);
                self.shown.push(up);
            } else if let Some(layer) = up.float.layer.of_messages()
                && let Body::Message(notice) = up.float.body
            {
                squeezed.unshown.push(Unshown {
                    notice,
                    layer,
                    expiry: up.due,
                    nth: up.nth,
                });
            } else {
                squeezed.ended.push((up.float, Ending::CannotShow));
            }
        }
        self.pause_tree(&squeezed.ended, now);
        let refused = self.bring_forward(screen, position, now);
        squeezed.ended.extend(refused);
        squeezed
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
        let mut ended = Ended::new();
        if let Some(at) = self.shown.iter().rposition(|up| wanted(&up.float)) {
            ended.push((self.shown.remove(at).float, Ending::Withdrawn));
            self.pause_tree(&ended, now);
        } else if let Some(at) = self.waiting.iter().position(wanted) {
            let float = self.waiting.remove(at);
            ended.extend(float.map(|float| (float, Ending::Withdrawn)));
        }
        ended.extend(self.bring_forward(screen.into(), position, now));
        ended
    }

    /// Ends every box, those on screen first, topmost first, as
    /// [`Ending::Gone`], and forgets the warnings that wait for the line.
    pub(crate) fn close_all(&mut self) -> Ended {
        self.waiting_lines.clear();
        let shown = self.shown.drain(..).rev().map(|up| up.float);
        shown
            .chain(self.waiting.drain(..))
            .map(|float| (float, Ending::Gone))
            .collect()
    }

    /// Takes down every message's box that has no time limit, no warning's,
    /// and says whether there was one.
    pub(crate) fn close_untimed(&mut self) -> bool {
        let before = self.shown.len();
        self.shown
            .retain(|up| up.float.layer != Layer::Message || up.due.is_some());
        self.shown.len() < before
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
                Body::Text(_) | Body::Line { .. } | Body::Message(_) => None,
            })
    }

    /// Whether the tree on screen does nothing with a key typed `at`: one
    /// typed less than [`ANSWER_GUARD`] after a prompt over the tree went.
    pub(crate) fn tree_is_paused(&self, at: Instant) -> bool {
        self.shown_tree()
            .and_then(|up| up.paused_until)
            .is_some_and(|until| at < until)
    }

    /// Has the tree on screen, if there is one, do nothing with keys for
    /// [`ANSWER_GUARD`] from `now` if a prompt is among `gone`, the boxes that
    /// just left the screen.
    fn pause_tree(&mut self, gone: &[(Float, Ending)], now: Instant) {
        if gone.iter().any(|(float, _)| float.layer == Layer::Prompt)
            && let Some(up) = self.shown.iter_mut().find(|up| up.float.tree().is_some())
        {
            up.paused_until = Some(now + ANSWER_GUARD);
        }
    }

    /// When the first box on screen to go by itself does, if one does.
    pub(crate) fn due(&self) -> Option<Instant> {
        self.shown.iter().filter_map(|up| up.due).min()
    }

    /// How many trees and prompts there are, counting those on screen.
    fn len(&self) -> usize {
        let shown = self
            .shown
            .iter()
            .filter(|up| !up.float.layer.holds_messages());
        shown.count() + self.waiting.len()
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
                self.put_up(float, panel, now);
            } else {
                ended.push((float, Ending::CannotShow));
            }
        }
        ended
    }

    /// Puts `float`, laid out as `panel`, on screen from `now`, over the
    /// boxes of its layer and those below.
    fn put_up(&mut self, float: Float, panel: Panel, now: Instant) {
        let at = self
            .shown
            .partition_point(|up| up.float.layer <= float.layer);
        let up = Shown {
            nth: self.number(),
            due: float.lasts.map(|lasts| now + lasts),
            float,
            panel,
            scroll: Scroll::default(),
            since: now,
            paused_until: None,
        };
        self.shown.insert(at, up);
    }
}

/// Whether `up` takes keys.
fn takes_keys(up: &Shown) -> bool {
    up.float.keys != KeyRule::Nothing
}

/// What tests ask of a client's boxes.
#[cfg(test)]
impl Boxes {
    /// The topmost prompt or tree on screen.
    pub(crate) fn shown(&self) -> Option<&Shown> {
        let mut topmost = self.shown.iter().rev();
        topmost.find(|up| !up.float.layer.holds_messages())
    }

    /// Every tree and prompt, those on screen first, topmost first, then
    /// those waiting, oldest first.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &Float> {
        let shown = self.shown.iter().rev().map(|up| &up.float);
        shown
            .filter(|float| !float.layer.holds_messages())
            .chain(&self.waiting)
    }

    /// What each message's box says, oldest first.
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
