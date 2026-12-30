//! Floating boxes, which the server draws over one client's panes: what each
//! shows, which keys it takes and how it can end. [`Boxes`] holds a client's.

use std::fmt;
use std::time::{Duration, Instant};

use flummux_config::BoxPosition;
use flummux_protocol::{Size, TermModes};

use crate::bindings::TableId;
use crate::copy::SearchDirection;
use crate::keys::{BoxKind, Button, InputAction, Key, MouseEvent, MouseKind, encode_key};
use crate::layout::Rect;
use crate::model::{PaneId, SessionId, WindowId, is_hidden};
use crate::render::{Panel, Wrap, full_panel, lay_out, lay_out_question};

mod boxes;
mod entry;
mod notice;
pub(crate) mod question;
pub(crate) mod tree;

pub(crate) use boxes::{Boxes, Ended, Unshown};
pub(crate) use entry::LineEntry;
use entry::Typed;
pub(crate) use notice::{NOTICE_TITLE, Notice};
pub(crate) use question::{Answer, Asker, Question, QuietGuard};
use question::{SeenLines, Summary};
use tree::Tree;

/// The most trees and prompts one client holds, counting those on screen. A
/// message, a warning or a question is not one of them.
pub(crate) const MAX_FLOATS: usize = 8;
/// How long an asking box ignores keys once it is shown, so a person already
/// typing into the pane beneath cannot answer it by accident. Also how long a
/// tree does nothing with the keys it takes once a prompt or a question over it
/// goes, or the selected line of a list of agents, so a key meant for that
/// cannot choose a line, and how long a person pauses before their keys act
/// again once a question goes by itself. Keys inside it are swallowed, not
/// queued.
pub(crate) const ANSWER_GUARD: Duration = Duration::from_millis(500);
/// How long no question shows on a client after one on its screen ended
/// without an answer. Until a question's own pause is over it holds back
/// every key, the prefix included, so without this an agent that asks again
/// and again could keep a person from their panes and from detaching.
pub(crate) const QUESTION_GAP: Duration = Duration::from_secs(5);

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

    /// The labels of a box whose body is laid out apart, both safe to draw
    /// already and whole.
    pub(crate) fn framing(title: String, footer: &str) -> Content {
        Content {
            title,
            body: String::new(),
            footer: Some(footer.to_owned()),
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
pub(crate) fn safe(text: &str, max: usize, lines: bool) -> String {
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
    /// The agent's question with this number, which waits for an answer.
    Question(u64),
    /// Nobody: it is a message or a warning, which no one waits for.
    Nobody,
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

/// What a box shows, with the state of what is typed into it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Body {
    /// Text alone.
    Text(Content),
    /// A line of text being typed.
    Line {
        /// What it says: its body is the text typed so far.
        content: Content,
        /// The line it takes.
        entry: LineEntry,
    },
    /// The tree of `choose-tree`, which fills the window area.
    Tree {
        /// What its frame says; its body is empty.
        content: Content,
        /// The tree.
        tree: Box<Tree>,
    },
    /// A message, which says where its box goes.
    Message(Notice),
    /// A question an agent asks.
    Question {
        /// Who asks, which its frame says.
        asker: Asker,
        /// The question, with what is answered so far.
        question: Box<Question>,
    },
}

/// Which keys a box takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum KeyRule {
    /// Only these, each of which answers it; every other key is swallowed.
    Named(Vec<Key>),
    /// Every key, chords included.
    Every,
    /// Every key typed without the prefix.
    Unprefixed,
    /// Every key, chords included, each of which closes it.
    AnyCloses,
    /// None: keys go on as if it were not there.
    Nothing,
}

impl KeyRule {
    /// How a box with this rule takes keys, for decoding them; `None` when
    /// it takes none.
    fn kind(&self) -> Option<BoxKind> {
        match self {
            KeyRule::Named(_) => Some(BoxKind::Named),
            KeyRule::Every => Some(BoxKind::Every),
            KeyRule::Unprefixed => Some(BoxKind::Unprefixed),
            KeyRule::AnyCloses => Some(BoxKind::AnyCloses),
            KeyRule::Nothing => None,
        }
    }
}

/// What the mouse does in a box that takes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BoxMouse {
    /// The wheel turns a notch, `back` when it turns up.
    Wheel {
        /// Whether it turns up.
        back: bool,
    },
    /// The left button is pressed inside the frame.
    Press {
        /// The row it is on, counted from the first body row on screen.
        row: usize,
    },
}

impl BoxMouse {
    /// What `event`, placed on the client's terminal, does in the box laid
    /// out as `panel`: `None` for an event outside it, a press on its frame,
    /// and any event that is neither a turn of the upright wheel nor a press
    /// of the left button.
    pub(crate) fn of(event: MouseEvent, panel: &Panel) -> Option<BoxMouse> {
        if !panel.rect.contains(event.col, event.row) {
            return None;
        }
        match event.kind {
            MouseKind::WheelUp => Some(BoxMouse::Wheel { back: true }),
            MouseKind::WheelDown => Some(BoxMouse::Wheel { back: false }),
            MouseKind::Press(Button::Left) => panel
                .body_row_at(event.col, event.row)
                .map(|row| BoxMouse::Press { row }),
            _ => None,
        }
    }
}

/// How big a box is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BoxSize {
    /// As big as what it says needs. A question that needs more rows than
    /// there is room for takes those there are and scrolls.
    Fit,
    /// The whole of its client's window area.
    Fill,
}

/// How far down a box that scrolls is.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Scroll {
    /// The line on its first row.
    pub(crate) top: usize,
}

impl Scroll {
    /// Moves down by `lines`, or up when they are negative, in a box of
    /// `total` lines that shows `rows` at once: no further than the first
    /// line or the last full view.
    pub(crate) fn by(&mut self, lines: i32, total: usize, rows: usize) {
        let distance = usize::try_from(lines.unsigned_abs()).unwrap_or(usize::MAX);
        let moved = if lines < 0 {
            self.top.saturating_sub(distance)
        } else {
            self.top.saturating_add(distance)
        };
        self.top = moved.min(total.saturating_sub(rows));
    }

    /// Moves no further than it takes to have `line` in view, in a box as
    /// [`Scroll::by`] says.
    pub(crate) fn reveal(&mut self, line: usize, total: usize, rows: usize) {
        self.top = self.top.clamp((line + 1).saturating_sub(rows.max(1)), line);
        self.by(0, total, rows);
    }
}

/// Which boxes a box belongs over, bottom to top.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Layer {
    /// `choose-tree`.
    Tree,
    /// A message, which takes no keys.
    Message,
    /// A question an agent asks.
    Question,
    /// A warning, which any key closes.
    Warning,
    /// A confirmation, or a prompt for a name or a search.
    Prompt,
}

impl Layer {
    /// It as a layer of messages, unless it holds boxes that wait their turn.
    fn of_messages(self) -> Option<MessageLayer> {
        match self {
            Layer::Message => Some(MessageLayer::Message),
            Layer::Warning => Some(MessageLayer::Warning),
            Layer::Tree | Layer::Question | Layer::Prompt => None,
        }
    }

    /// Whether messages and warnings go in it, rather than boxes that wait
    /// their turn.
    pub(crate) fn holds_messages(self) -> bool {
        self.of_messages().is_some()
    }

    /// Whether its boxes, on screen or waiting, are bounded by
    /// [`MAX_FLOATS`]. Whoever asks a question bounds those.
    fn is_bounded(self) -> bool {
        match self {
            Layer::Tree | Layer::Prompt => true,
            Layer::Message | Layer::Question | Layer::Warning => false,
        }
    }
}

/// The layers a [`Notice`] can go in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MessageLayer {
    /// [`Layer::Message`].
    Message,
    /// [`Layer::Warning`].
    Warning,
}

impl From<MessageLayer> for Layer {
    fn from(layer: MessageLayer) -> Layer {
        match layer {
            MessageLayer::Message => Layer::Message,
            MessageLayer::Warning => Layer::Warning,
        }
    }
}

/// A box to show one client, which tells it something or asks it for one of
/// the keys that answer it, a line of text or a choice from a tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Float {
    /// What it shows.
    pub(crate) body: Body,
    /// Which keys it takes.
    pub(crate) keys: KeyRule,
    /// Whether it takes the mouse.
    pub(crate) mouse: bool,
    /// How big it is.
    pub(crate) size: BoxSize,
    /// Which boxes it belongs over.
    pub(crate) layer: Layer,
    /// How long it stays once shown; `None`: until it is answered.
    pub(crate) lasts: Option<Duration>,
    /// Who is told how it ended.
    pub(crate) opener: Opener,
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
        let content = Content::new(title, entry.text(), footer)
            .wrapped_by_width()
            .with_caret();
        Float {
            body: Body::Line { content, entry },
            keys: KeyRule::Every,
            mouse: false,
            size: BoxSize::Fit,
            layer: Layer::Prompt,
            lasts: None,
            opener,
        }
    }

    /// The box of `notice` in `layer`: any key closes a warning's, and a
    /// message's takes none.
    fn message(notice: Notice, layer: MessageLayer) -> Float {
        Float {
            lasts: notice.lasts,
            body: Body::Message(notice),
            keys: match layer {
                MessageLayer::Warning => KeyRule::AnyCloses,
                MessageLayer::Message => KeyRule::Nothing,
            },
            mouse: false,
            size: BoxSize::Fit,
            layer: layer.into(),
            opener: Opener::Nobody,
        }
    }

    /// What it says, unless it is a message or a question.
    #[cfg(test)]
    pub(crate) fn content(&self) -> &Content {
        match &self.body {
            Body::Text(content) | Body::Line { content, .. } | Body::Tree { content, .. } => {
                content
            }
            body @ (Body::Message(_) | Body::Question { .. }) => panic!("{body:?} has none"),
        }
    }

    /// The tree it shows, if it shows one.
    pub(crate) fn tree(&self) -> Option<&Tree> {
        match &self.body {
            Body::Tree { tree, .. } => Some(tree),
            Body::Text(_) | Body::Line { .. } | Body::Message(_) | Body::Question { .. } => None,
        }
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
            BoxPosition::Center => Rect::at_origin(self.size),
            _ => self.window,
        }
    }
}

impl From<Size> for Screen {
    /// A terminal with no status bar: its window area is all of it.
    fn from(size: Size) -> Screen {
        Screen {
            size,
            window: Rect::at_origin(size),
        }
    }
}

/// `float` laid out on `screen`: a message at its own position; any other box
/// over the whole of the window area if it fills that ([`BoxSize::Fill`]),
/// else at `position`, or centred on the terminal when it does not fit there,
/// or for a question, which scrolls, has too little room there.
/// `None` when it does not fit.
fn panel_for(float: &Float, screen: Screen, position: BoxPosition) -> Option<Panel> {
    let content = match &float.body {
        Body::Message(notice) => return notice.panel(&float.keys, screen),
        Body::Question { asker, question } => {
            return lay_out_question(asker, question, screen, position)
                .or_else(|| lay_out_question(asker, question, screen, BoxPosition::Center));
        }
        Body::Text(content) | Body::Line { content, .. } | Body::Tree { content, .. } => content,
    };
    match float.size {
        BoxSize::Fill => full_panel(content, screen.window),
        BoxSize::Fit => lay_out(content, screen, position)
            .or_else(|| lay_out(content, screen, BoxPosition::Center)),
    }
}

/// How a box ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Ending {
    /// One of its named keys was typed.
    Answered(Key),
    /// A key cancelled it, for a line of text, a tree or a question, or closed
    /// it, for a warning.
    Dismissed,
    /// Its time ran out.
    TimedOut,
    /// Its client detached, left, lost its session, or the server stopped; or
    /// the client is unknown or attached to nothing, so it was never shown.
    Gone,
    /// The client held [`MAX_FLOATS`] trees and prompts already.
    Displaced,
    /// It does not fit the client's screen.
    CannotShow,
    /// Its opener took it back.
    Withdrawn,
    /// Enter answered a box that takes a line of text.
    Entered,
    /// Enter answered a question with this.
    Chosen(Answer),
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
            Ending::Chosen(_) => f.write_str("chosen"),
        }
    }
}

/// A box on a client's screen.
#[derive(Debug, Clone)]
pub(crate) struct Shown {
    /// The box.
    pub(crate) float: Float,
    /// Its layout for the client's size.
    pub(crate) panel: Panel,
    /// How far down it is, if it scrolls.
    pub(crate) scroll: Scroll,
    /// When it was shown.
    pub(crate) since: Instant,
    /// The pause its keys wait for, if it is a question.
    quiet: QuietGuard,
    /// Whether it is the topmost box that takes keys.
    has_keys: bool,
    /// What the person has seen of a question's options.
    seen: SeenLines,
    /// The summary of its answer, while it shows that in place of the
    /// question.
    summary: Option<Box<Summary>>,
    /// When its time runs out, if it has a time.
    pub(crate) due: Option<Instant>,
    /// For a tree, until when it does nothing with keys, once a prompt or a
    /// question over it has gone, or the selected line of a list of agents:
    /// they may have been meant for that.
    paused_until: Option<Instant>,
    /// Which of the boxes and messages shown to its client it is, counting
    /// from 1.
    nth: u64,
}

/// What a client's input action does to a box on its screen.
#[derive(Debug, Clone, PartialEq, Eq)]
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
    /// Whether a key of the read, not one a warning took, has already
    /// taken down the client's message, so that no later key takes down one
    /// the read itself showed.
    pub(crate) message_cleared: bool,
    /// Whether what is being acted on is known to be all that the read types:
    /// nothing typed came before it, and nothing at all comes after it.
    pub(crate) alone: bool,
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
            alone: false,
            at,
        }
    }
}

impl Shown {
    /// Its message for the line instead, if it is one.
    fn into_unshown(self) -> Option<Unshown> {
        let Body::Message(notice) = self.float.body else {
            return None;
        };
        Some(Unshown {
            notice,
            layer: self.float.layer.of_messages()?,
            expiry: self.due,
            nth: self.nth,
        })
    }

    /// Shows it laid out as `panel`, from the line it was scrolled to if
    /// that leaves the view full, and with the highlighted row of a question
    /// in view. At another width its lines are others, so that what was seen
    /// of them is [forgotten](Shown::forget_rewrapped).
    fn lay_out_as(&mut self, panel: Panel) {
        let before = std::mem::replace(&mut self.panel, panel);
        self.scroll_by(0);
        if before.body_size().cols != self.panel.body_size().cols {
            self.forget_rewrapped(&before);
        }
        self.reveal_highlight();
    }

    /// How many lines it shows at once.
    fn rows_in_view(&self) -> usize {
        usize::from(self.panel.body_size().rows)
    }

    /// Scrolls it down by `lines`, or up when they are negative, as far as
    /// [`Scroll::by`] lets it.
    fn scroll_by(&mut self, lines: i32) {
        let rows = self.rows_in_view();
        self.scroll.by(lines, self.panel.lines(), rows);
        self.panel.scroll_to(self.scroll);
    }

    /// What `action`, typed at `now` into a pane in `modes`, does to this box.
    ///
    /// The mouse, which is for
    /// [`State::mouse_in_box`](crate::state::State::mouse_in_box), and host
    /// focus reports pass. So does a paste: it never answers or closes a box,
    /// and is judged by where it began, in
    /// [`State::paste_swallowed`](crate::state::State::paste_swallowed). Any
    /// key closes a warning, at once. Any other box is answered only by an
    /// action that is exactly one of its keys, a root key or the bytes the
    /// pane's modes give it, typed at least [`ANSWER_GUARD`] after it was
    /// shown; it swallows every other key, the key after the prefix included,
    /// so a burst of typing that arrives in one read cannot answer it.
    /// Whether part of another key came after `action` in its read is for the
    /// caller to judge.
    pub(crate) fn takes(&self, action: &InputAction, modes: TermModes, now: Instant) -> Take {
        if matches!(
            action,
            InputAction::Mouse(_) | InputAction::Focus(_) | InputAction::Paste { .. }
        ) {
            return Take::Pass;
        }
        match self.float.keys {
            KeyRule::Nothing => return Take::Pass,
            KeyRule::AnyCloses => return Take::End(Ending::Dismissed),
            KeyRule::Named(_) | KeyRule::Every | KeyRule::Unprefixed => {}
        }
        if now < self.since + ANSWER_GUARD {
            return Take::Swallow;
        }
        self.answer(action, modes)
            .map_or(Take::Swallow, |key| Take::End(Ending::Answered(key)))
    }

    /// The one of this box's keys that `action` is exactly, if any.
    fn answer(&self, action: &InputAction, modes: TermModes) -> Option<Key> {
        let KeyRule::Named(keys) = &self.float.keys else {
            return None;
        };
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

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::command::Direction;
    use crate::keys::{KeyCode, Mods};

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
    pub(crate) const SIZE: Size = Size { cols: 80, rows: 24 };
    pub(crate) const CENTER: BoxPosition = BoxPosition::Center;

    /// A confirmation prompt that no confirmation waits for, saying `text`,
    /// answered by `keys`, lasting `lasts` once shown.
    pub(crate) fn float(text: &str, keys: &[Key], lasts: Option<Duration>) -> Float {
        Float {
            body: Body::Text(Content::new("Box", text, None)),
            keys: KeyRule::Named(keys.to_vec()),
            mouse: false,
            size: BoxSize::Fit,
            layer: Layer::Prompt,
            lasts,
            opener: Opener::Confirm(u64::MAX),
        }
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
            (
                Ending::Chosen(question::tests::answer(&[1], Some("secret"))),
                "chosen",
            ),
        ];
        for (ending, text) in read {
            assert_eq!(ending.to_string(), text);
        }
    }

    /// The Escape key.
    pub(crate) const ESCAPE: Key = Key {
        code: KeyCode::Escape,
        mods: NO_MODS,
    };
    /// A pane that asked its terminal for nothing.
    pub(crate) const MODES: TermModes = TermModes {
        app_cursor: false,
        app_keypad: false,
        bracketed_paste: false,
    };

    /// A box answered by `keys`, on an 80x24 screen since `since`.
    fn shown(keys: &[Key], since: Instant) -> Shown {
        let float = float("q", keys, None);
        let panel = lay_out(float.content(), SIZE.into(), CENTER).expect("a short box fits");
        Shown {
            float,
            panel,
            scroll: Scroll::default(),
            since,
            quiet: QuietGuard::new(since),
            has_keys: true,
            seen: SeenLines::default(),
            summary: None,
            due: None,
            paused_until: None,
            nth: 1,
        }
    }

    pub(crate) fn forward(bytes: &[u8]) -> InputAction {
        InputAction::Forward(bytes.to_vec())
    }

    pub(crate) fn prefix_key(c: char) -> InputAction {
        let key = Key {
            code: KeyCode::Char(c),
            mods: NO_MODS,
        };
        InputAction::Key {
            key,
            table: TableId::PREFIX,
        }
    }

    pub(crate) fn root_key(key: Key) -> InputAction {
        InputAction::Key {
            key,
            table: TableId::ROOT,
        }
    }

    pub(crate) fn mouse_press() -> InputAction {
        InputAction::Mouse(MouseEvent {
            kind: MouseKind::Press(Button::Left),
            col: 40,
            row: 12,
            mods: NO_MODS,
        })
    }

    /// A prompt for a new name of `@0`, which starts as `prefill`.
    pub(crate) fn line_box(prefill: &str) -> Float {
        let entry = LineEntry::new(prefill, 64);
        let opener = Opener::Rename(Renaming::Window(WindowId(0)));
        Float::taking_line("Rename", Some("Enter renames"), entry, opener)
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
    fn a_paste_passes_a_box() {
        let t0 = Instant::now();
        let late = t0 + ANSWER_GUARD;
        let s = shown(&[Y], t0);
        for starts in [true, false] {
            let paste = InputAction::Paste {
                bytes: b"y".to_vec(),
                starts,
            };
            assert_eq!(s.takes(&paste, MODES, late), Take::Pass, "{starts}");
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
