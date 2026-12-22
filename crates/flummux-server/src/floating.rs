//! Floating panes: boxes the server draws over one client's panes, queued
//! per client, timed by the state's clock, and each ended exactly once.

use std::collections::VecDeque;
use std::fmt;
use std::time::{Duration, Instant};

use flummux_config::BoxPosition;
use flummux_protocol::{Size, TermModes};

use crate::bindings::TableId;
use crate::copy::SearchDirection;
use crate::keys::{BoxKind, InputAction, Key, Taker, encode_key};
use crate::layout::Rect;
use crate::model::{PaneId, SessionId, WindowId, is_hidden};
use crate::render::{Panel, Wrap, full_panel, lay_out};

mod entry;
pub(crate) mod tree;

pub(crate) use entry::LineEntry;
use entry::Typed;
use tree::Tree;

/// The most boxes one client holds, counting the one on screen.
pub(crate) const MAX_FLOATS: usize = 8;
/// How long an asking box ignores keys once it is shown, so a person already
/// typing into the pane beneath cannot answer it by accident. Keys inside it
/// are swallowed, not queued.
pub(crate) const ANSWER_GUARD: Duration = Duration::from_millis(500);

/// The most characters a title keeps.
pub(crate) const MAX_TITLE_CHARS: usize = 64;
/// The most characters a footer keeps.
pub(crate) const MAX_FOOTER_CHARS: usize = 64;
/// The most characters a body keeps.
pub(crate) const MAX_BODY_CHARS: usize = 1024;

/// What a floating box says, safe to draw: every hidden character is marked
/// and each part is bounded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Content {
    /// The text on the top edge.
    pub(crate) title: String,
    /// The text inside; `\n` starts a line.
    pub(crate) body: String,
    /// The text on the bottom edge, such as the keys that answer.
    pub(crate) footer: Option<String>,
    /// How the body breaks a line too long for the box.
    pub(crate) wrap: Wrap,
    /// Whether the terminal cursor is shown just after the last character
    /// of the body, as for a line being typed.
    pub(crate) caret: bool,
}

impl Content {
    /// Content for the given text, which may be untrusted. Each
    /// [`is_hidden`] character becomes U+FFFD (the body keeps `\n`), and text
    /// past a bound is cut and ends in `…`.
    pub(crate) fn new(title: &str, body: &str, footer: Option<&str>) -> Content {
        Content {
            title: safe(title, MAX_TITLE_CHARS, false),
            body: safe(body, MAX_BODY_CHARS, true),
            footer: footer.map(|f| safe(f, MAX_FOOTER_CHARS, false)),
            wrap: Wrap::Words,
            caret: false,
        }
    }

    /// This content with the cursor shown after its body.
    pub(crate) fn with_caret(self) -> Content {
        Content {
            caret: true,
            ..self
        }
    }

    /// This content with `body` in place of its own, made safe as
    /// [`Content::new`] does.
    pub(crate) fn with_body(&self, body: &str) -> Content {
        Content {
            body: safe(body, MAX_BODY_CHARS, true),
            ..self.clone()
        }
    }

    /// This content with its body wrapped by width alone, every character
    /// kept ([`Wrap::Width`]), for a body whose every character counts.
    pub(crate) fn wrapped_by_width(self) -> Content {
        Content {
            wrap: Wrap::Width,
            ..self
        }
    }

    /// Whether a screen wide and tall enough lays it out, which for a body
    /// wrapped by width means showing every character of it.
    pub(crate) fn shows_whole(&self) -> bool {
        let largest = Size::new(u16::MAX, u16::MAX);
        lay_out(self, largest.into(), BoxPosition::Center).is_some()
    }
}

/// `text` with hidden characters marked (but `\n` kept when `lines`), cut to
/// `max` characters with a final `…` when it was longer.
fn safe(text: &str, max: usize, lines: bool) -> String {
    let mut marked: String = text
        .chars()
        .take(max + 1)
        .map(|c| {
            if is_hidden(c) && !(lines && c == '\n') {
                '\u{FFFD}'
            } else {
                c
            }
        })
        .collect();
    if marked.chars().count() > max {
        marked = marked.chars().take(max - 1).collect();
        marked.push('…');
    }
    marked
}

/// Who opened a box, so who hears how it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Opener {
    /// Nobody: a box that shows a text, which is not told how it ended.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "messages are no longer shown in these boxes")
    )]
    Message,
    /// The confirmation prompt with this number, which settles the
    /// confirmation waiting for it.
    Confirm(u64),
    /// The prompt for a new name, which renames what it names when Enter
    /// answers it.
    Rename(Renaming),
    /// `choose-tree`, whose choice is handed back when it is made.
    Tree,
    /// The prompt for a search's text, which searches a pane's copy when
    /// Enter answers it.
    Search(Searching),
}

/// What a rename prompt renames, fixed when the prompt opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Renaming {
    /// This window.
    Window(WindowId),
    /// This session.
    Session(SessionId),
}

/// What a search prompt searches, fixed when the prompt opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Searching {
    /// The pane in copy mode whose copy is searched.
    pub(crate) pane: PaneId,
    /// Which way the search goes.
    pub(crate) direction: SearchDirection,
    /// How many times to search, each from the match before.
    pub(crate) count: u32,
}

/// A box to show one client: what it says and what ends it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Float {
    /// What it says.
    pub(crate) content: Content,
    /// The keys that answer it; empty: it only shows, and any key, or the
    /// key after the prefix, closes it, unless it takes a line of text.
    pub(crate) keys: Vec<Key>,
    /// How long it stays once shown; `None`: until a key.
    pub(crate) lasts: Option<Duration>,
    /// Who is told how it ended.
    pub(crate) opener: Opener,
    /// The line of text it takes, if it takes one: its body shows the text.
    pub(crate) entry: Option<LineEntry>,
    /// The tree it shows, for `choose-tree`: it fills the screen and takes
    /// the keys typed without the prefix.
    pub(crate) tree: Option<Box<Tree>>,
}

impl Float {
    /// A box titled `title` with `footer` that takes a line of text, which
    /// `entry` starts as, shown with a caret after it and lasting until it is
    /// answered; `opener` is told how it ended.
    pub(crate) fn taking_line(
        title: &str,
        footer: Option<&str>,
        entry: LineEntry,
        opener: Opener,
    ) -> Float {
        Float {
            content: Content::new(title, entry.text(), footer)
                .wrapped_by_width()
                .with_caret(),
            keys: Vec::new(),
            lasts: None,
            opener,
            entry: Some(entry),
            tree: None,
        }
    }

    /// Whether it asks: only its named keys answer it, or, when it takes a
    /// line of text, Enter does, or it is a tree.
    pub(crate) fn asks(&self) -> bool {
        !self.keys.is_empty() || self.entry.is_some() || self.tree.is_some()
    }
}

/// A client's terminal as its boxes are laid out on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Screen {
    /// The whole terminal, over which a box at [`BoxPosition::Center`] is
    /// centred.
    pub(crate) size: Size,
    /// The part of it the status bar leaves, which a tree fills and a box at
    /// any other position stays inside, so the bar stays in sight above or
    /// below it.
    pub(crate) window: Rect,
}

impl Screen {
    /// The part of the terminal a box at `position` is placed in: all of it
    /// for [`BoxPosition::Center`], the window area for any other.
    pub(crate) fn area(self, position: BoxPosition) -> Rect {
        match position {
            BoxPosition::Center => Rect {
                col: 0,
                row: 0,
                cols: self.size.cols,
                rows: self.size.rows,
            },
            _ => self.window,
        }
    }
}

impl From<Size> for Screen {
    /// A terminal with no status bar: its window area is all of it.
    fn from(size: Size) -> Screen {
        Screen {
            size,
            window: Rect {
                col: 0,
                row: 0,
                cols: size.cols,
                rows: size.rows,
            },
        }
    }
}

/// `float` laid out on `screen`: a tree over the whole of its window area,
/// any other box at `position`, or centred on the terminal when it does not
/// fit there. `None` when it does not fit at all.
fn panel_for(float: &Float, screen: Screen, position: BoxPosition) -> Option<Panel> {
    if float.tree.is_some() {
        let mut panel = full_panel(&float.content, screen.window.size())?;
        panel.rect.col = screen.window.col;
        panel.rect.row = screen.window.row;
        Some(panel)
    } else {
        lay_out(&float.content, screen, position)
            .or_else(|| lay_out(&float.content, screen, BoxPosition::Center))
    }
}

/// How a box ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ending {
    /// One of its named keys was typed.
    Answered(Key),
    /// A key closed a box that only shows.
    Dismissed,
    /// Its time ran out.
    TimedOut,
    /// Its client detached, left, lost its session, or the server stopped; or
    /// the client is unknown or attached to nothing, so it was never shown.
    Gone,
    /// The client's queue was full.
    Displaced,
    /// It does not fit the client's screen.
    CannotShow,
    /// Its opener took it back.
    Withdrawn,
    /// Enter answered a box that takes a line of text.
    Entered,
}

impl fmt::Display for Ending {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Ending::Answered(key) => write!(f, "answered {key}"),
            Ending::Dismissed => f.write_str("dismissed"),
            Ending::TimedOut => f.write_str("timed out"),
            Ending::Gone => f.write_str("client gone"),
            Ending::Displaced => f.write_str("displaced"),
            Ending::CannotShow => f.write_str("cannot show"),
            Ending::Withdrawn => f.write_str("withdrawn"),
            Ending::Entered => f.write_str("entered"),
        }
    }
}

/// The box on a client's screen.
#[derive(Debug, Clone)]
pub(crate) struct Shown {
    /// The box.
    pub(crate) float: Float,
    /// Its layout for the client's size.
    pub(crate) panel: Panel,
    /// When it was shown.
    pub(crate) since: Instant,
    /// When its time runs out, if it has a time.
    pub(crate) due: Option<Instant>,
    /// Which of the boxes shown to its client it is, counting from 1.
    nth: u64,
}

/// What a client's input action does to the box on its screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Take {
    /// Nothing: the action goes on as if no box were up.
    Pass,
    /// The box takes the action, which does nothing else, and stays.
    Swallow,
    /// The box takes the action, which does nothing else, and ends as this.
    End(Ending),
}

/// What one read of a client's input has come to so far, as its actions are
/// decoded and acted on one step at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReadSoFar {
    /// Whether the read held a paste: none of its keys is typed into a box,
    /// answers one or closes one
    /// ([`State::float_takes`](crate::state::State::float_takes)).
    pub(crate) pasted: bool,
    /// Whether a key of the read, not one a message box took, has already
    /// taken down the client's message, so that no later key takes down one the read itself showed.
    pub(crate) message_cleared: bool,
    /// When the keys being acted on were typed: when the read arrived, or
    /// for a key given up on at its deadline, when the read that left it
    /// held did.
    pub(crate) at: Instant,
}

impl ReadSoFar {
    /// A read that arrived `at`, which held a paste when `pasted`, none of
    /// whose actions has been acted on yet.
    pub(crate) fn new(pasted: bool, at: Instant) -> Self {
        Self {
            pasted,
            message_cleared: false,
            at,
        }
    }
}

impl Shown {
    /// What `action`, typed at `now` into a pane in `modes`, does to this box.
    ///
    /// The mouse and host focus reports pass. So does a paste: it never
    /// answers or closes a box, and is judged by where it began, in
    /// [`State::paste_swallowed`](crate::state::State::paste_swallowed). Any
    /// key ends a box that only shows. A box that asks is answered only by an
    /// action that is exactly one of its keys, a root key or the bytes the
    /// pane's modes give it, typed at least [`ANSWER_GUARD`] after it was
    /// shown; it swallows every other key, the key after the prefix
    /// included, so a burst of typing that arrives in one read cannot answer
    /// it. Whether part of another key came after `action` in its read is
    /// for the caller to judge.
    pub(crate) fn takes(&self, action: &InputAction, modes: TermModes, now: Instant) -> Take {
        if matches!(
            action,
            InputAction::Mouse(_) | InputAction::Focus(_) | InputAction::Paste { .. }
        ) {
            return Take::Pass;
        }
        if !self.float.asks() {
            return Take::End(Ending::Dismissed);
        }
        if now < self.since + ANSWER_GUARD {
            return Take::Swallow;
        }
        self.answer(action, modes)
            .map_or(Take::Swallow, |key| Take::End(Ending::Answered(key)))
    }

    /// The one of this box's keys that `action` is exactly, if any.
    fn answer(&self, action: &InputAction, modes: TermModes) -> Option<Key> {
        let keys = &self.float.keys;
        match action {
            InputAction::Key {
                key,
                table: TableId::ROOT,
            } => keys.contains(key).then_some(*key),
            InputAction::Forward(bytes) if !bytes.is_empty() => keys
                .iter()
                .copied()
                .find(|&key| encode_key(key, modes) == *bytes),
            _ => None,
        }
    }
}

/// How boxes ended, oldest first.
pub(crate) type Ended = Vec<(Float, Ending)>;

/// One client's boxes: the one on screen and those waiting behind it, oldest
/// first. Whenever the front empties the next waiting box is shown, so a
/// box waits only while another is on screen.
#[derive(Debug, Default)]
pub(crate) struct Floats {
    /// The box on screen.
    shown: Option<Shown>,
    /// The boxes behind it, oldest first.
    waiting: VecDeque<Float>,
    /// How many boxes have been on screen, so that each has a number of its
    /// own.
    brought: u64,
}

impl Floats {
    /// Queues `float`, showing it at once if no box is on screen. Past
    /// [`MAX_FLOATS`] the oldest waiting box that only shows is displaced to
    /// make room; when every waiting box asks, `float` itself is.
    pub(crate) fn open(
        &mut self,
        float: Float,
        screen: impl Into<Screen>,
        position: BoxPosition,
        now: Instant,
    ) -> Ended {
        let mut ended = Ended::new();
        if self.len() >= MAX_FLOATS {
            let Some(at) = self.waiting.iter().position(|w| !w.asks()) else {
                return vec![(float, Ending::Displaced)];
            };
            if let Some(dropped) = self.waiting.remove(at) {
                ended.push((dropped, Ending::Displaced));
            }
        }
        self.waiting.push_back(float);
        self.bring_forward(screen.into(), position, now, &mut ended);
        ended
    }

    /// How the box on screen takes the client's keys, if there is one.
    pub(crate) fn taker(&self) -> Option<Taker> {
        let shown = self.shown.as_ref()?;
        let kind = if shown.float.tree.is_some() {
            BoxKind::Tree
        } else if shown.float.keys.is_empty() {
            BoxKind::Every
        } else {
            BoxKind::Asks
        };
        Some(Taker::Box {
            nth: shown.nth,
            kind,
        })
    }

    /// What typing `action` does to the box on screen when it takes a line
    /// of text, which it does at once. `None` when no box is on screen or the
    /// one that is takes no text.
    ///
    /// The mouse and host focus reports and pastes pass. A key of any table
    /// but the root one (after the prefix or a switch to a named table) is
    /// swallowed. Other keys are typed as the bytes the pane's
    /// modes give them: Enter answers, Escape, `C-c` and `C-g` cancel. The
    /// box is laid out again for the new text, and ends when it no longer
    /// fits `screen`.
    pub(crate) fn type_into(
        &mut self,
        action: &InputAction,
        modes: TermModes,
        screen: impl Into<Screen>,
        position: BoxPosition,
    ) -> Option<Take> {
        let shown = self.shown.as_mut()?;
        let entry = shown.float.entry.as_mut()?;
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
        Some(match entry.type_bytes(bytes) {
            Typed::Entered => Take::End(Ending::Entered),
            Typed::Cancelled => Take::End(Ending::Dismissed),
            Typed::Unchanged => Take::Swallow,
            Typed::Changed => {
                shown.float.content = shown.float.content.with_body(entry.text());
                match panel_for(&shown.float, screen.into(), position) {
                    Some(panel) => {
                        shown.panel = panel;
                        Take::Swallow
                    }
                    None => Take::End(Ending::CannotShow),
                }
            }
        })
    }

    /// Ends the box on screen as `ending`, and shows the next.
    pub(crate) fn end_shown(
        &mut self,
        ending: Ending,
        screen: impl Into<Screen>,
        position: BoxPosition,
        now: Instant,
    ) -> Ended {
        let mut ended = Ended::new();
        if let Some(shown) = self.shown.take() {
            ended.push((shown.float, ending));
        }
        self.bring_forward(screen.into(), position, now, &mut ended);
        ended
    }

    /// Ends the box on screen if its time is up at `now`. The next one's
    /// time starts now.
    pub(crate) fn expire(
        &mut self,
        screen: impl Into<Screen>,
        position: BoxPosition,
        now: Instant,
    ) -> Ended {
        if self.due().is_some_and(|due| due <= now) {
            self.end_shown(Ending::TimedOut, screen, position, now)
        } else {
            Ended::new()
        }
    }

    /// Lays the box on screen out again on `screen` at `position`, one of
    /// which has changed, ending it when it no longer fits. Its time carries
    /// on.
    pub(crate) fn resize(
        &mut self,
        screen: impl Into<Screen>,
        position: BoxPosition,
        now: Instant,
    ) -> Ended {
        let screen = screen.into();
        let Some(shown) = &mut self.shown else {
            return Ended::new();
        };
        match panel_for(&shown.float, screen, position) {
            Some(panel) => {
                shown.panel = panel;
                Ended::new()
            }
            None => self.end_shown(Ending::CannotShow, screen, position, now),
        }
    }

    /// Ends the first box `wanted` picks, the one on screen before those
    /// waiting, as [`Ending::Withdrawn`]. When it was on screen the next is
    /// shown.
    pub(crate) fn withdraw(
        &mut self,
        wanted: impl Fn(&Float) -> bool,
        screen: impl Into<Screen>,
        position: BoxPosition,
        now: Instant,
    ) -> Ended {
        if self
            .shown
            .as_ref()
            .is_some_and(|shown| wanted(&shown.float))
        {
            return self.end_shown(Ending::Withdrawn, screen, position, now);
        }
        let at = self.waiting.iter().position(wanted);
        at.and_then(|at| self.waiting.remove(at))
            .map(|float| (float, Ending::Withdrawn))
            .into_iter()
            .collect()
    }

    /// Ends every box, the one on screen first, as [`Ending::Gone`].
    pub(crate) fn close_all(&mut self) -> Ended {
        self.shown
            .take()
            .map(|shown| shown.float)
            .into_iter()
            .chain(self.waiting.drain(..))
            .map(|float| (float, Ending::Gone))
            .collect()
    }

    /// The box on screen.
    pub(crate) fn shown(&self) -> Option<&Shown> {
        self.shown.as_ref()
    }

    /// Whether the box on screen is a tree.
    pub(crate) fn shows_tree(&self) -> bool {
        self.shown
            .as_ref()
            .is_some_and(|shown| shown.float.tree.is_some())
    }

    /// The tree on screen, if the box on screen is one.
    pub(crate) fn shown_tree_mut(&mut self) -> Option<&mut Tree> {
        self.shown.as_mut()?.float.tree.as_deref_mut()
    }

    /// Every box, the one on screen first, then those waiting, oldest first.
    #[cfg(test)]
    pub(crate) fn iter(&self) -> impl Iterator<Item = &Float> {
        self.shown
            .iter()
            .map(|shown| &shown.float)
            .chain(&self.waiting)
    }

    /// When the box on screen's time runs out, if it has a time.
    pub(crate) fn due(&self) -> Option<Instant> {
        self.shown.as_ref()?.due
    }

    /// How many boxes there are, counting the one on screen.
    pub(crate) fn len(&self) -> usize {
        usize::from(self.shown.is_some()) + self.waiting.len()
    }

    /// Shows the oldest waiting box if none is on screen, laid out on
    /// `screen` at `position`; a box that cannot be laid out ends as
    /// [`Ending::CannotShow`] and the next is tried.
    fn bring_forward(
        &mut self,
        screen: Screen,
        position: BoxPosition,
        now: Instant,
        ended: &mut Ended,
    ) {
        while self.shown.is_none() {
            let Some(float) = self.waiting.pop_front() else {
                return;
            };
            match panel_for(&float, screen, position) {
                Some(panel) => {
                    self.brought += 1;
                    self.shown = Some(Shown {
                        nth: self.brought,
                        due: float.lasts.map(|lasts| now + lasts),
                        float,
                        panel,
                        since: now,
                    });
                }
                None => ended.push((float, Ending::CannotShow)),
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::command::Direction;
    use crate::keys::{Button, KeyCode, Mods, MouseEvent, MouseKind};

    #[test]
    fn content_marks_hidden_characters_and_keeps_line_breaks() {
        let c = Content::new("a\u{202e}b\n", "x\ny\u{200b}\x1b[31m", Some("k\tl"));
        assert_eq!(c.title, "a\u{FFFD}b\u{FFFD}");
        assert_eq!(c.body, "x\ny\u{FFFD}\u{FFFD}[31m");
        assert_eq!(c.footer.as_deref(), Some("k\u{FFFD}l"));
    }

    #[test]
    fn content_is_bounded() {
        let c = Content::new(
            &"t".repeat(100),
            &"b".repeat(100 * 1024),
            Some(&"f".repeat(65)),
        );
        assert_eq!(c.title.chars().count(), MAX_TITLE_CHARS);
        assert!(c.title.ends_with('…'));
        assert_eq!(c.body.chars().count(), MAX_BODY_CHARS);
        assert!(c.body.ends_with('…'));
        assert_eq!(c.footer.unwrap().chars().count(), MAX_FOOTER_CHARS);
        assert_eq!(Content::new("t", "short", None).body, "short");
    }

    /// The `y` key.
    pub(crate) const Y: Key = Key {
        code: KeyCode::Char('y'),
        mods: NO_MODS,
    };
    /// The `n` key.
    pub(crate) const N: Key = Key {
        code: KeyCode::Char('n'),
        mods: NO_MODS,
    };
    /// No modifiers held.
    const NO_MODS: Mods = Mods {
        ctrl: false,
        meta: false,
        shift: false,
    };
    const SIZE: Size = Size { cols: 80, rows: 24 };
    const SMALL: Size = Size { cols: 20, rows: 5 };
    const CENTER: BoxPosition = BoxPosition::Center;
    const FIVE_SECONDS: Duration = Duration::from_secs(5);
    /// No box ended.
    const NOTHING: [(Float, Ending); 0] = [];

    /// A box from a message, saying `text`, answered by `keys`, lasting
    /// `lasts` once shown.
    pub(crate) fn float(text: &str, keys: &[Key], lasts: Option<Duration>) -> Float {
        Float {
            content: Content::new("Box", text, None),
            keys: keys.to_vec(),
            lasts,
            opener: Opener::Message,
            entry: None,
            tree: None,
        }
    }

    fn body(f: &Floats) -> Option<&str> {
        f.shown().map(|s| s.float.content.body.as_str())
    }

    /// A queue holding `shown` on screen and `waiting` behind it, in order.
    fn queued(shown: Float, waiting: impl IntoIterator<Item = Float>, now: Instant) -> Floats {
        let mut f = Floats::default();
        assert_eq!(f.open(shown, SIZE, CENTER, now), NOTHING);
        for w in waiting {
            assert_eq!(f.open(w, SIZE, CENTER, now), NOTHING);
        }
        f
    }

    #[test]
    fn boxes_show_one_at_a_time_oldest_first() {
        let t0 = Instant::now();
        let mut f = Floats::default();
        assert_eq!(f.open(float("a", &[], None), SIZE, CENTER, t0), NOTHING);
        assert_eq!(f.open(float("b", &[], None), SIZE, CENTER, t0), NOTHING);
        assert_eq!(body(&f), Some("a"));
        let ended = f.end_shown(Ending::Dismissed, SIZE, CENTER, t0);
        assert_eq!(ended, [(float("a", &[], None), Ending::Dismissed)]);
        assert_eq!(body(&f), Some("b"));
    }

    #[test]
    fn a_full_queue_drops_the_oldest_waiting_box_that_shows() {
        let t0 = Instant::now();
        let showing = (2..8).map(|n| float(&n.to_string(), &[], None));
        let waiting = std::iter::once(float("1", &[Y], None)).chain(showing);
        let mut f = queued(float("0", &[Y], None), waiting, t0);
        assert_eq!(f.len(), MAX_FLOATS);
        let ended = f.open(float("8", &[], None), SIZE, CENTER, t0);
        assert_eq!(ended, [(float("2", &[], None), Ending::Displaced)]);
        assert_eq!(f.len(), MAX_FLOATS);
        assert_eq!(body(&f), Some("0"));
        assert_eq!(f.waiting.back(), Some(&float("8", &[], None)));
    }

    #[test]
    fn a_full_queue_of_asking_boxes_refuses_the_new_one() {
        let t0 = Instant::now();
        let waiting = (1..8).map(|n| float(&n.to_string(), &[Y], None));
        let mut f = queued(float("0", &[Y], None), waiting, t0);
        let ninth = float("9", &[Y, N], None);
        let ended = f.open(ninth.clone(), SIZE, CENTER, t0);
        assert_eq!(ended, [(ninth, Ending::Displaced)]);
        assert_eq!(f.len(), MAX_FLOATS);
        assert_eq!(body(&f), Some("0"));
    }

    #[test]
    fn a_box_times_out_from_when_it_is_shown() {
        let t0 = Instant::now();
        let second = Duration::from_secs(1);
        let mut f = Floats::default();
        f.open(float("a", &[], Some(second)), SIZE, CENTER, t0);
        f.open(float("b", &[], Some(second)), SIZE, CENTER, t0);
        assert_eq!(f.due(), Some(t0 + second));
        let later = t0 + FIVE_SECONDS;
        let ended = f.expire(SIZE, CENTER, later);
        assert_eq!(ended, [(float("a", &[], Some(second)), Ending::TimedOut)]);
        assert_eq!(body(&f), Some("b"));
        assert_eq!(f.due(), Some(later + second));
        let just_before = later + Duration::from_millis(999);
        assert_eq!(f.expire(SIZE, CENTER, just_before), NOTHING);
        assert_eq!(f.expire(SIZE, CENTER, later + second).len(), 1);
        assert_eq!((f.len(), f.due()), (0, None));
    }

    #[test]
    fn no_time_means_no_deadline() {
        let t0 = Instant::now();
        let mut f = queued(float("a", &[], None), [], t0);
        assert_eq!(f.due(), None);
        assert_eq!(
            f.expire(SIZE, CENTER, t0 + Duration::from_secs(86_400)),
            NOTHING
        );
        assert_eq!(body(&f), Some("a"));
    }

    #[test]
    fn a_box_that_cannot_be_drawn_ends_and_the_next_comes_forward() {
        let t0 = Instant::now();
        let long = "x".repeat(200);
        let mut f = Floats::default();
        let ended = f.open(float(&long, &[], None), SMALL, CENTER, t0);
        assert_eq!(ended, [(float(&long, &[], None), Ending::CannotShow)]);
        assert_eq!(f.open(float("hi", &[], None), SMALL, CENTER, t0), NOTHING);
        assert_eq!(body(&f), Some("hi"));
        assert_eq!(
            f.resize(SIZE, CENTER, t0),
            NOTHING,
            "a box that still fits stays"
        );
        let ended = f.resize(Size::new(5, 5), CENTER, t0);
        assert_eq!(ended, [(float("hi", &[], None), Ending::CannotShow)]);
        assert!(f.shown().is_none());
        assert_eq!(f.len(), 0);
    }

    #[test]
    fn a_resize_lays_the_shown_box_out_again_and_keeps_its_time() {
        let t0 = Instant::now();
        let mut f = queued(float("hi", &[], Some(FIVE_SECONDS)), [], t0);
        let later = t0 + Duration::from_secs(1);
        assert_eq!(f.resize(SMALL, CENTER, later), NOTHING);
        let shown = f.shown().unwrap();
        assert_eq!(
            shown.panel.rect.col,
            (SMALL.cols - shown.panel.rect.cols) / 2
        );
        assert_eq!((shown.since, shown.due), (t0, Some(t0 + FIVE_SECONDS)));
    }

    fn titled(title: &str) -> impl Fn(&Float) -> bool + use<'_> {
        move |f| f.content.body == title
    }

    /// A queue holding `shown` with `waiting` behind it, after withdrawing
    /// the box whose body is `title`, and what that ended.
    fn withdrawn(
        shown: Float,
        waiting: impl IntoIterator<Item = Float>,
        title: &str,
    ) -> (Floats, Ended) {
        let t0 = Instant::now();
        let mut f = queued(shown, waiting, t0);
        let ended = f.withdraw(titled(title), SIZE, CENTER, t0);
        (f, ended)
    }

    #[test]
    fn withdrawing_the_shown_box_shows_the_next() {
        let (f, ended) = withdrawn(float("a", &[], None), [float("b", &[], None)], "a");
        assert_eq!(
            ended.as_slice(),
            [(float("a", &[], None), Ending::Withdrawn)]
        );
        assert_eq!(body(&f), Some("b"));
    }

    #[test]
    fn withdrawing_a_waiting_box_leaves_the_shown_one() {
        let (f, ended) = withdrawn(float("a", &[], None), [float("b", &[Y], None)], "b");
        assert_eq!(
            ended.as_slice(),
            [(float("b", &[Y], None), Ending::Withdrawn)]
        );
        assert_eq!((body(&f), f.len()), (Some("a"), 1));
    }

    #[test]
    fn withdrawing_what_is_not_there_ends_nothing() {
        let (f, ended) = withdrawn(float("a", &[], None), [float("b", &[], None)], "c");
        assert_eq!(ended.as_slice(), NOTHING);
        assert_eq!((body(&f), f.len()), (Some("a"), 2));
    }

    #[test]
    fn close_all_ends_every_box_as_gone() {
        let t0 = Instant::now();
        let mut f = queued(
            float("a", &[], None),
            [float("b", &[Y], None), float("c", &[], None)],
            t0,
        );
        let ended = f.close_all();
        let gone = |text: &str, keys: &[Key]| (float(text, keys, None), Ending::Gone);
        assert_eq!(ended, [gone("a", &[]), gone("b", &[Y]), gone("c", &[])]);
        assert_eq!((f.len(), f.due()), (0, None));
        assert!(f.shown().is_none());
    }

    #[test]
    fn an_asking_box_ends_every_way_it_can() {
        let t0 = Instant::now();
        let q = || float("q", &[Y, N], Some(FIVE_SECONDS));
        let long = || float(&"x".repeat(200), &[Y, N], Some(FIVE_SECONDS));
        let asking = || queued(q(), [], t0);

        let answered = asking().end_shown(Ending::Answered(N), SIZE, CENTER, t0);
        assert_eq!(answered, [(q(), Ending::Answered(N))]);

        let timed_out = asking().expire(SIZE, CENTER, t0 + FIVE_SECONDS);
        assert_eq!(timed_out, [(q(), Ending::TimedOut)]);

        let gone = queued(q(), [q()], t0).close_all();
        assert_eq!(gone, [(q(), Ending::Gone), (q(), Ending::Gone)]);

        let mut full = queued(q(), std::iter::repeat_with(q).take(MAX_FLOATS - 1), t0);
        assert_eq!(full.open(q(), SIZE, CENTER, t0), [(q(), Ending::Displaced)]);

        let cannot = Floats::default().open(long(), SMALL, CENTER, t0);
        assert_eq!(cannot, [(long(), Ending::CannotShow)]);

        let shrunk = asking().resize(Size::new(5, 5), CENTER, t0);
        assert_eq!(shrunk, [(q(), Ending::CannotShow)]);
    }

    #[test]
    fn endings_read_plainly() {
        let read = [
            (Ending::Answered(Y), "answered y"),
            (Ending::Dismissed, "dismissed"),
            (Ending::TimedOut, "timed out"),
            (Ending::Gone, "client gone"),
            (Ending::Displaced, "displaced"),
            (Ending::CannotShow, "cannot show"),
            (Ending::Withdrawn, "withdrawn"),
            (Ending::Entered, "entered"),
        ];
        for (ending, text) in read {
            assert_eq!(ending.to_string(), text);
        }
        assert!(float("q", &[Y], None).asks());
        assert!(!float("q", &[], None).asks());
    }

    /// The Escape key.
    pub(crate) const ESCAPE: Key = Key {
        code: KeyCode::Escape,
        mods: NO_MODS,
    };
    /// A pane that asked its terminal for nothing.
    const MODES: TermModes = TermModes {
        app_cursor: false,
        app_keypad: false,
        bracketed_paste: false,
    };

    /// A box answered by `keys`, on an 80x24 screen since `since`.
    fn shown(keys: &[Key], since: Instant) -> Shown {
        let float = float("q", keys, None);
        let panel = lay_out(&float.content, SIZE.into(), CENTER).expect("a short box fits");
        Shown {
            float,
            panel,
            since,
            due: None,
            nth: 1,
        }
    }

    fn forward(bytes: &[u8]) -> InputAction {
        InputAction::Forward(bytes.to_vec())
    }

    fn prefix_key(c: char) -> InputAction {
        let key = Key {
            code: KeyCode::Char(c),
            mods: NO_MODS,
        };
        InputAction::Key {
            key,
            table: TableId::PREFIX,
        }
    }

    fn root_key(key: Key) -> InputAction {
        InputAction::Key {
            key,
            table: TableId::ROOT,
        }
    }

    fn mouse_press() -> InputAction {
        InputAction::Mouse(MouseEvent {
            kind: MouseKind::Press(Button::Left),
            col: 40,
            row: 12,
            mods: NO_MODS,
        })
    }

    /// A box with a line of text, which `prefill` starts.
    fn entry_float(prefill: &str) -> Float {
        let entry = LineEntry::new(prefill, 64);
        Float::taking_line("Rename", Some("Enter renames"), entry, Opener::Message)
    }

    #[test]
    fn a_box_with_a_line_takes_keys_as_text() {
        let mut f = Floats::default();
        f.open(entry_float("sh"), SIZE, CENTER, Instant::now());
        assert_eq!(
            f.type_into(&forward(b"ell"), MODES, SIZE, CENTER),
            Some(Take::Swallow)
        );
        assert_eq!(f.shown().unwrap().float.content.body, "shell");
        assert_eq!(
            f.type_into(&prefix_key('d'), MODES, SIZE, CENTER),
            Some(Take::Swallow)
        );
        assert_eq!(
            f.type_into(&mouse_press(), MODES, SIZE, CENTER),
            Some(Take::Pass)
        );
        assert_eq!(
            f.type_into(&root_key(Y), MODES, SIZE, CENTER),
            Some(Take::Swallow)
        );
        assert_eq!(f.shown().unwrap().float.content.body, "shelly");
        assert_eq!(
            f.type_into(&forward(b"\r"), MODES, SIZE, CENTER),
            Some(Take::End(Ending::Entered))
        );
        assert_eq!(
            f.type_into(&forward(b"\x1b"), MODES, SIZE, CENTER),
            Some(Take::End(Ending::Dismissed))
        );
        let mut plain = Floats::default();
        plain.open(float("q", &[Y], None), SIZE, CENTER, Instant::now());
        assert_eq!(plain.type_into(&forward(b"y"), MODES, SIZE, CENTER), None);
        assert_eq!(
            Floats::default().type_into(&forward(b"y"), MODES, SIZE, CENTER),
            None
        );
    }

    #[test]
    fn a_box_with_a_line_follows_its_text_and_ends_when_it_cannot_show_it() {
        let mut f = Floats::default();
        f.open(entry_float(""), SMALL, CENTER, Instant::now());
        let rows = |f: &Floats| f.shown().unwrap().panel.rect.rows;
        assert_eq!(rows(&f), 3);
        let sixteen = forward(b"abcdefghijklmnop");
        assert_eq!(
            f.type_into(&sixteen, MODES, SMALL, CENTER),
            Some(Take::Swallow)
        );
        assert_eq!(rows(&f), 4, "the text wraps onto a second line");
        let thirty_two = forward(b"abcdefghijklmnopqrstuvwxyzabcdef");
        assert_eq!(
            f.type_into(&thirty_two, MODES, SMALL, CENTER),
            Some(Take::End(Ending::CannotShow))
        );
    }

    #[test]
    fn a_box_with_a_line_keeps_its_position_until_it_outgrows_the_window_area() {
        let screen = Screen {
            size: Size::new(20, 4),
            window: Rect {
                col: 0,
                row: 1,
                cols: 20,
                rows: 3,
            },
        };
        let position = BoxPosition::TopLeft;
        let mut f = Floats::default();
        f.open(entry_float(""), screen, position, Instant::now());
        let place = |f: &Floats| {
            let rect = f.shown().unwrap().panel.rect;
            (rect.col, rect.row, rect.rows)
        };
        assert_eq!(place(&f), (0, 1, 3));
        let mut typed = |bytes| f.type_into(&forward(bytes), MODES, screen, position);
        assert_eq!(typed(b"a"), Some(Take::Swallow));
        assert_eq!(place(&f), (0, 1, 3));
        let mut typed = |bytes| f.type_into(&forward(bytes), MODES, screen, position);
        assert_eq!(typed(b"bcdefghijklmnop"), Some(Take::Swallow));
        assert_eq!(place(&f), (1, 0, 4), "centred over the bar");
    }

    #[test]
    fn a_box_with_a_line_asks_and_so_never_closes_on_any_key() {
        assert!(entry_float("x").asks());
        let mut f = Floats::default();
        f.open(entry_float("x"), SIZE, CENTER, Instant::now());
        let shown = f.shown().unwrap();
        assert_eq!(
            shown.takes(&forward(b"z"), MODES, shown.since + ANSWER_GUARD),
            Take::Swallow
        );
    }

    #[test]
    fn a_showing_box_takes_any_key_and_passes_the_mouse() {
        let t0 = Instant::now();
        let s = shown(&[], t0);
        let dismissed = Take::End(Ending::Dismissed);
        assert_eq!(s.takes(&forward(b"abc"), MODES, t0), dismissed);
        assert_eq!(s.takes(&prefix_key('d'), MODES, t0), dismissed);
        assert_eq!(s.takes(&InputAction::Focus(true), MODES, t0), Take::Pass);
        assert_eq!(s.takes(&mouse_press(), MODES, t0), Take::Pass);
    }

    #[test]
    fn an_asking_box_answers_only_to_exactly_one_of_its_keys() {
        let t0 = Instant::now();
        let late = t0 + ANSWER_GUARD;
        let s = shown(&[Y, N, ESCAPE], t0);
        let answered = |key| Take::End(Ending::Answered(key));
        assert_eq!(s.takes(&forward(b"y"), MODES, late), answered(Y));
        assert_eq!(s.takes(&forward(b"\x1b"), MODES, late), answered(ESCAPE));
        assert_eq!(s.takes(&root_key(N), MODES, late), answered(N));
        let others = [
            forward(b"a"),
            forward(b"yy"),
            forward(b"\x1by"),
            prefix_key('y'),
            forward(b"\x1b[200~y\x1b[201~"),
        ];
        for other in others {
            assert_eq!(s.takes(&other, MODES, late), Take::Swallow, "{other:?}");
        }
        assert_eq!(s.takes(&InputAction::Focus(false), MODES, late), Take::Pass);
        assert_eq!(s.takes(&mouse_press(), MODES, late), Take::Pass);
    }

    #[test]
    fn a_paste_passes_every_box() {
        let t0 = Instant::now();
        let late = t0 + ANSWER_GUARD;
        for keys in [&[][..], &[Y]] {
            let s = shown(keys, t0);
            for starts in [true, false] {
                let paste = InputAction::Paste {
                    bytes: b"y".to_vec(),
                    starts,
                };
                assert_eq!(s.takes(&paste, MODES, late), Take::Pass, "{keys:?}");
            }
        }
    }

    #[test]
    fn keys_inside_the_guard_never_answer() {
        let t0 = Instant::now();
        let s = shown(&[Y], t0);
        let y = forward(b"y");
        let just_before = t0 + ANSWER_GUARD.saturating_sub(Duration::from_millis(1));
        assert_eq!(s.takes(&y, MODES, just_before), Take::Swallow);
        assert_eq!(s.takes(&root_key(Y), MODES, just_before), Take::Swallow);
        let at_the_guard = t0 + ANSWER_GUARD;
        assert_eq!(
            s.takes(&y, MODES, at_the_guard),
            Take::End(Ending::Answered(Y))
        );
    }

    #[test]
    fn an_answer_is_read_in_the_pane_s_key_modes() {
        let t0 = Instant::now();
        let late = t0 + ANSWER_GUARD;
        let up = Key {
            code: KeyCode::Arrow(Direction::Up),
            mods: NO_MODS,
        };
        let s = shown(&[up], t0);
        let app = TermModes {
            app_cursor: true,
            ..MODES
        };
        let answered = Take::End(Ending::Answered(up));
        assert_eq!(s.takes(&forward(b"\x1bOA"), app, late), answered);
        assert_eq!(s.takes(&forward(b"\x1b[A"), MODES, late), answered);
        assert_eq!(s.takes(&forward(b"\x1b[A"), app, late), Take::Swallow);
    }
}
