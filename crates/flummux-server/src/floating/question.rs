//! A question an agent asks a person: what it says and who asks it, which of
//! its rows is highlighted, and what the person's keys and pastes make of it.

mod shown;

pub(super) use shown::SeenLines;

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use flummux_protocol::MAX_ZEROWIDTH;
use flummux_protocol::TermModes;

use super::{ANSWER_GUARD, Body, BoxSize, Float, KeyRule, Layer, LineEntry, Opener, Typed};
use crate::command::Direction;
use crate::keys::{Key, KeyCode, Mods, PASTE_END, PASTE_START, encode_key};
use crate::model::{hidden_marked, is_hidden};
use crate::render::{clusters, text_width};

/// The most characters a question's title has.
const MAX_TITLE: usize = 64;
/// The most characters its text has.
const MAX_TEXT: usize = 2000;
/// The most options it has: each has a digit for a key.
const MAX_CHOICES: usize = 9;
/// The most characters an option's label has.
const MAX_LABEL: usize = 100;
/// The most characters an option's description has.
const MAX_DESCRIPTION: usize = 500;
/// The most bytes a person types as an answer.
const MAX_ENTRY_BYTES: usize = 4096;

/// What an agent asks, as it wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QuestionText {
    /// The line over the text, if any.
    pub(crate) title: Option<String>,
    /// The question; `\n` starts a line.
    pub(crate) text: String,
    /// The options to choose from.
    pub(crate) options: Vec<Choice>,
    /// Whether several options may be chosen.
    pub(crate) multiple: bool,
    /// Whether the person may type an answer. Without options they always
    /// may.
    pub(crate) allow_text: bool,
}

/// An option of a question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Choice {
    /// Its name, on one line.
    pub(crate) label: String,
    /// What is said under it; `\n` starts a line.
    pub(crate) description: Option<String>,
}

/// A part of a question is over its limit. None is ever cut, so the question
/// cannot be shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the question is too long to show")]
pub(crate) struct TooLong;

/// What a person answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Answer {
    /// The options chosen, counted from 0, in ascending order.
    pub(crate) chosen: Vec<u8>,
    /// The text typed, if it is part of the answer.
    pub(crate) text: Option<String>,
}

/// What a key did to a question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Pressed {
    /// It is drawn again with its highlighted row in view.
    Redraw,
    /// Nothing.
    Ignored,
    /// It scrolls down by this many views, or up when negative.
    Scroll(i32),
    /// Enter answered it, with this.
    Submit(Answer),
    /// The person closed it without an answer.
    Dismiss,
}

/// Who asks a question, safe to draw: every hidden character is marked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Asker {
    /// The agent's id, `agent 0`, which the server gave it.
    id: String,
    /// The name the agent chose itself, or nothing.
    name: String,
    /// The place of its pane, `session:window.pane`, if it has one.
    place: Option<String>,
}

impl Asker {
    /// The agent `id`, which calls itself `name` (nothing if it does not) and
    /// whose pane is at `place`.
    pub(crate) fn new(id: &str, name: &str, place: Option<&str>) -> Asker {
        Asker {
            id: id.to_owned(),
            name: hidden_marked(name.to_owned()),
            place: place.map(|place| hidden_marked(place.to_owned())),
        }
    }

    /// The title of its box, for `cols` columns. The agent chose its name, so
    /// the name alone is shortened to make the rest fit, down to nothing.
    /// A title still too long then is cut at its end, which says so with `…`:
    /// the start of a place may be another place.
    pub(crate) fn title(&self, cols: usize) -> String {
        let place = self.place.as_ref();
        let rest = place.map_or_else(|| " asks".to_owned(), |place| format!(" in {place} asks"));
        let room = cols.saturating_sub(text_width(&self.id) + 1 + text_width(&rest));
        let title = match shortened(&self.name, room) {
            Some(name) => format!("{} {name}{rest}", self.id),
            None => format!("{}{rest}", self.id),
        };
        shortened(&title, cols).unwrap_or_default()
    }

    /// Whether `title`, as [`Asker::title`] cut it, has the whole id.
    pub(crate) fn is_named_in(&self, title: &str) -> bool {
        title.starts_with(&self.id)
    }
}

/// `text` in at most `cols` columns, ending in `…` when it was longer; `None`
/// when that leaves nothing of it.
fn shortened(text: &str, cols: usize) -> Option<String> {
    if text_width(text) <= cols {
        return (!text.trim().is_empty()).then(|| text.to_owned());
    }
    let mut left = cols.checked_sub(1)?;
    let kept = clusters(text).take_while(|cluster| {
        let fits = cluster.width <= left;
        left = left.saturating_sub(cluster.width);
        fits
    });
    let kept: String = kept.map(|cluster| cluster.text).collect();
    (!kept.trim().is_empty()).then(|| format!("{kept}…"))
}

/// A question on its way to an answer.
///
/// Its rows are its options, then the text row if it takes text. They are
/// counted from 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Question {
    /// The line over the text, if any.
    pub(crate) title: Option<String>,
    /// What is asked; `\n` starts a line.
    pub(crate) text: String,
    /// The options.
    pub(crate) choices: Vec<Choice>,
    /// Whether several options may be chosen.
    pub(crate) multiple: bool,
    /// The text typed so far, if it takes text.
    pub(crate) entry: Option<LineEntry>,
    /// The options toggled on.
    toggled: BTreeSet<u8>,
    /// The row highlighted, if one is.
    highlighted: Option<usize>,
    /// While a paste goes into the text row, the last bytes of it that mean
    /// nothing until more arrive.
    pasting: Option<Vec<u8>>,
}

impl Question {
    /// The question `asks` asks, with nothing answered yet and each hidden
    /// character made U+FFFD, but for the line breaks of the text and the
    /// descriptions. That `asks` has a text and labels at all is for the
    /// caller to see to.
    ///
    /// # Errors
    ///
    /// [`TooLong`] if a part of it is over its limit.
    pub(crate) fn new(asks: &QuestionText) -> Result<Question, TooLong> {
        if asks.options.len() > MAX_CHOICES {
            return Err(TooLong);
        }
        let title = asks.title.as_deref();
        let choice = |option: &Choice| {
            let description = option.description.as_deref();
            Ok(Choice {
                label: safe_line(&option.label, MAX_LABEL)?,
                description: description
                    .map(|text| safe_text(text, MAX_DESCRIPTION))
                    .transpose()?,
            })
        };
        let choices = asks.options.iter().map(choice);
        let takes_text = asks.allow_text || asks.options.is_empty();
        Ok(Question {
            title: title.map(|text| safe_line(text, MAX_TITLE)).transpose()?,
            text: safe_text(&asks.text, MAX_TEXT)?,
            choices: choices.collect::<Result<_, TooLong>>()?,
            multiple: asks.multiple,
            entry: takes_text.then(|| LineEntry::for_answer(MAX_ENTRY_BYTES)),
            toggled: BTreeSet::new(),
            highlighted: asks.options.is_empty().then_some(0),
            pasting: None,
        })
    }

    /// The row highlighted, if one is.
    pub(crate) fn highlighted(&self) -> Option<usize> {
        self.highlighted
    }

    /// Whether the text row is highlighted, so that keys are text.
    pub(crate) fn is_typing(&self) -> bool {
        self.entry.is_some() && self.highlighted == Some(self.choices.len())
    }

    /// Whether option `at` is toggled on.
    pub(crate) fn is_toggled(&self, at: usize) -> bool {
        u8::try_from(at).is_ok_and(|at| self.toggled.contains(&at))
    }

    /// Highlights row `at`, if there is one.
    pub(crate) fn highlight(&mut self, at: usize) {
        if at < self.rows() {
            self.highlighted = Some(at);
        }
    }

    /// Acts on `key`, typed without the prefix.
    pub(crate) fn press(&mut self, key: Key) -> Pressed {
        if key.mods != Mods::default() {
            return Pressed::Ignored;
        }
        match key.code {
            KeyCode::Escape | KeyCode::Char('\x03' | '\x07') => Pressed::Dismiss,
            KeyCode::Char('\r' | '\n') => self.answer().map_or(Pressed::Ignored, Pressed::Submit),
            KeyCode::PageUp => Pressed::Scroll(-1),
            KeyCode::PageDown => Pressed::Scroll(1),
            KeyCode::Arrow(Direction::Up) => self.go_up(),
            KeyCode::Arrow(Direction::Down) => self.go_down(),
            KeyCode::Char(_) if self.is_typing() => self.type_key(key),
            KeyCode::Char(c) => self.press_character(c),
            _ => Pressed::Ignored,
        }
    }

    /// Acts on `c`, typed with no row or an option highlighted.
    fn press_character(&mut self, c: char) -> Pressed {
        match (c, self.highlighted) {
            ('k', _) => self.go_up(),
            ('j', _) => self.go_down(),
            (' ', Some(at)) if self.multiple => self.toggle(at),
            ('1'..='9', _) => self.pick(c),
            _ => Pressed::Ignored,
        }
    }

    /// Takes `bytes`, a paste or the next part of one that began in the text
    /// row, brackets included, and says whether they changed the text. One
    /// that begins while another row is highlighted goes nowhere. A line
    /// break or a tab becomes a space, and a character the row
    /// [does not take](LineEntry::for_answer) is dropped.
    pub(crate) fn paste(&mut self, bytes: &[u8]) -> bool {
        let (mut held, bytes) = match self.pasting.take() {
            Some(held) => (held, bytes),
            None if self.is_typing() => {
                let inside = bytes.strip_prefix(PASTE_START);
                (Vec::new(), inside.unwrap_or(bytes))
            }
            None => return false,
        };
        held.extend_from_slice(bytes);
        let end = held
            .windows(PASTE_END.len())
            .position(|window| window == PASTE_END);
        if let Some(end) = end {
            held.truncate(end);
        } else {
            let whole = held.len() - unfinished(&held);
            self.pasting = Some(held.split_off(whole));
        }
        let text: String = held.utf8_chunks().map(|chunk| chunk.valid()).collect();
        let text = text.replace("\r\n", " ").replace(['\r', '\n', '\t'], " ");
        self.entry.as_mut().is_some_and(|entry| entry.add(&text))
    }

    /// Whether a paste that began in the text row goes on.
    pub(super) fn is_pasting(&self) -> bool {
        self.pasting.is_some()
    }

    /// Forgets a paste that went quiet before its end.
    pub(super) fn forget_paste(&mut self) {
        self.pasting = None;
    }

    /// How many rows can be highlighted.
    fn rows(&self) -> usize {
        self.choices.len() + usize::from(self.entry.is_some())
    }

    /// Highlights the row above, or the last from the first or from none.
    fn go_up(&mut self) -> Pressed {
        let above = self.highlighted.and_then(|at| at.checked_sub(1));
        self.highlight(above.unwrap_or(self.rows().saturating_sub(1)));
        Pressed::Redraw
    }

    /// Highlights the row below, or the first from the last or from none.
    fn go_down(&mut self) -> Pressed {
        let below = self.highlighted.map(|at| at + 1);
        self.highlight(below.filter(|&at| at < self.rows()).unwrap_or(0));
        Pressed::Redraw
    }

    /// Highlights the option `digit` names, and toggles it when several are
    /// allowed.
    fn pick(&mut self, digit: char) -> Pressed {
        let number = digit.to_digit(10).and_then(|n| usize::try_from(n).ok());
        let at = number.and_then(|n| n.checked_sub(1));
        let Some(at) = at.filter(|&at| at < self.choices.len()) else {
            return Pressed::Ignored;
        };
        self.highlight(at);
        if self.multiple {
            self.toggle(at)
        } else {
            Pressed::Redraw
        }
    }

    /// Toggles option `at`.
    fn toggle(&mut self, at: usize) -> Pressed {
        let Ok(at) = u8::try_from(at) else {
            return Pressed::Ignored;
        };
        if !self.toggled.remove(&at) {
            self.toggled.insert(at);
        }
        Pressed::Redraw
    }

    /// Types `key` into the text row.
    fn type_key(&mut self, key: Key) -> Pressed {
        let bytes = encode_key(key, TermModes::default());
        match self.entry.as_mut().map(|entry| entry.type_bytes(&bytes)) {
            Some(Typed::Changed) => Pressed::Redraw,
            _ => Pressed::Ignored,
        }
    }

    /// What Enter answers now, if there is anything to answer: when several
    /// options are allowed, those toggled and the text typed; else the
    /// highlighted option or, from the text row, the text. Text of nothing
    /// but spaces is none.
    fn answer(&self) -> Option<Answer> {
        let typed = self.entry.as_ref().map(LineEntry::text);
        let text = typed
            .filter(|text| !text.trim().is_empty())
            .map(str::to_owned);
        let answer = if self.multiple {
            Answer {
                chosen: self.toggled.iter().copied().collect(),
                text,
            }
        } else if self.is_typing() {
            Answer {
                chosen: Vec::new(),
                text,
            }
        } else {
            Answer {
                chosen: vec![u8::try_from(self.highlighted?).ok()?],
                text: None,
            }
        };
        (!answer.chosen.is_empty() || answer.text.is_some()).then_some(answer)
    }
}

/// How many of the last of `bytes`, part of a paste, mean nothing until more
/// arrive: the start of its end bracket, of a character or of a line break.
fn unfinished(bytes: &[u8]) -> usize {
    let ends_in_bracket = |&len: &usize| bytes.ends_with(&PASTE_END[..len]);
    if let Some(len) = (1..PASTE_END.len()).rev().find(ends_in_bracket) {
        return len;
    }
    if bytes.ends_with(b"\r") {
        return 1;
    }
    let cut_short = |&len: &usize| {
        let tail = bytes.len().checked_sub(len).map(|at| &bytes[at..]);
        tail.is_some_and(|tail| {
            std::str::from_utf8(tail)
                .is_err_and(|err| err.valid_up_to() == 0 && err.error_len().is_none())
        })
    };
    (1..4).find(cut_short).unwrap_or(0)
}

/// `text`, of at most `max` characters, with each hidden character marked.
fn safe_line(text: &str, max: usize) -> Result<String, TooLong> {
    marked(text, max, false)
}

/// `text`, of at most `max` characters, with each hidden character but `\n`
/// marked.
fn safe_text(text: &str, max: usize) -> Result<String, TooLong> {
    marked(text, max, true)
}

/// `text` with each hidden character, but for `\n` when it has `lines`, made
/// U+FFFD, and so each combining mark with nothing before it on its line,
/// which would show on what flummux wrote there or not at all.
///
/// # Errors
///
/// [`TooLong`] when it has more than `max` characters, or more marks on one
/// than a cell shows.
fn marked(text: &str, max: usize, lines: bool) -> Result<String, TooLong> {
    if text.chars().nth(max).is_some() {
        return Err(TooLong);
    }
    let mut starts_line = true;
    let marked: String = text
        .chars()
        .map(|c| {
            let is_break = lines && c == '\n';
            let is_bare = starts_line && text_width(c.encode_utf8(&mut [0; 4])) == 0;
            starts_line = is_break;
            if (is_hidden(c) && !is_break) || is_bare {
                '\u{FFFD}'
            } else {
                c
            }
        })
        .collect();
    let shows = clusters(&marked).all(|cluster| cluster.text.chars().count() <= MAX_ZEROWIDTH + 1);
    if shows { Ok(marked) } else { Err(TooLong) }
}

impl Float {
    /// The box in which `asker` asks `question`, up for `lasts` once shown or
    /// until it is answered; question `number` is told how it ended.
    pub(crate) fn question(
        asker: Asker,
        question: Question,
        number: u64,
        lasts: Option<Duration>,
    ) -> Float {
        Float {
            body: Body::Question {
                asker,
                question: Box::new(question),
            },
            keys: KeyRule::Every,
            mouse: true,
            size: BoxSize::Scroll,
            layer: Layer::Question,
            lasts,
            opener: Opener::Question(number),
        }
    }
}

/// Holds back a person's keys until they have paused for [`ANSWER_GUARD`], so
/// that someone typing when a question comes up cannot answer it by accident.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct QuietGuard {
    /// When the pause began: the question came up, or a key was held back.
    since: Instant,
}

impl QuietGuard {
    /// A pause that begins at `since`.
    pub(crate) fn new(since: Instant) -> QuietGuard {
        QuietGuard { since }
    }

    /// Whether a key typed at `at` acts. One that does not begins the pause
    /// again.
    pub(crate) fn lets(&mut self, at: Instant) -> bool {
        let lets = self.has_passed(at);
        if !lets {
            self.since = self.since.max(at);
        }
        lets
    }

    /// Whether the pause is over at `at`.
    pub(crate) fn has_passed(self, at: Instant) -> bool {
        at >= self.since + ANSWER_GUARD
    }
}

#[cfg(test)]
pub(crate) mod tests;
