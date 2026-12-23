//! A question's box: its title and text, then its numbered options and the
//! row its answer is typed on; and the summary that shows an answer of several
//! options there before it is sent.
//!
//! What flummux writes before a row (an option's number and tick, the mark of
//! the text row) is bold, which nothing the agent wrote ever is, and every
//! other line of an option is indented past its number. So no text passes for
//! a row that can be chosen.

use std::ops::Range;

use flummux_config::BoxPosition;
use flummux_protocol::{Attrs, Cell};

use super::floating::{LABEL_PADDING, Panel, frame, rows_in_sight, text_cols, widest_box};
use super::style::BorderStyle;
use super::text::{Wrap, text_width, wrap};
use super::tree::line_cells;
use crate::floating::{Answer, Asker, Content, LineEntry, Question, Screen};
use crate::format::Span;

/// What stands on the text row while it is highlighted and nothing is typed
/// there.
const TYPE_HERE: &str = "type an answer";
/// What stands there while it is not highlighted, so that keys are not text.
const MOVE_HERE: &str = "move here to type an answer";
/// What stands over the answer in a summary.
const ANSWER_HEADING: &str = "Your answer:";

/// Some of a question's text, laid out on lines of its own.
struct Block<'a> {
    /// What flummux writes before its first line; its other lines are
    /// indented as far.
    head: String,
    /// The text.
    text: &'a str,
    /// The attributes of the text.
    attrs: Attrs,
    /// How it breaks a line too long for the box.
    wrap: Wrap,
    /// A text that may take its place, broken at words, for which it is never
    /// too small.
    stands_in: &'a str,
}

impl<'a> Block<'a> {
    /// `text`, plain, behind `head`.
    fn new(head: String, text: &'a str) -> Block<'a> {
        Block {
            head,
            text,
            attrs: Attrs::EMPTY,
            wrap: Wrap::Words,
            stands_in: "",
        }
    }

    /// The columns it takes on lines of any length.
    fn width(&self) -> usize {
        let lines = self.text.split('\n').chain([self.stands_in]);
        text_width(&self.head) + lines.map(text_width).max().unwrap_or(0)
    }

    /// Its text broken into lines, in a box of `cols` columns.
    fn lines(&self, cols: u16) -> Vec<String> {
        let indent = u16::try_from(text_width(&self.head)).unwrap_or(cols);
        let cols = cols.saturating_sub(indent);
        let mut lines = wrap(self.text, cols, self.wrap);
        let least = wrap(self.stands_in, cols, Wrap::Words).len();
        lines.resize(lines.len().max(least), String::new());
        lines
    }

    /// Its cells, a row for each line, in a box of `cols` columns, reversed
    /// if it is `highlighted`.
    fn cells(&self, cols: u16, highlighted: bool) -> Vec<Vec<Cell>> {
        let reverse = if highlighted {
            Attrs::REVERSE
        } else {
            Attrs::EMPTY
        };
        let span = |attrs: Attrs, text: String| Span {
            style: BorderStyle {
                attrs: attrs | reverse,
                ..BorderStyle::PLAIN
            },
            text,
        };
        let mut head = self.head.clone();
        let rows = self.lines(cols).into_iter().map(|line| {
            let blank = " ".repeat(text_width(&head));
            let before = std::mem::replace(&mut head, blank);
            let spans = vec![span(Attrs::BOLD, before), span(self.attrs, line)];
            line_cells("", spans, cols, highlighted)
        });
        rows.collect()
    }
}

/// What comes over the rows of `question`: its title, its text and a blank
/// line.
fn prose(question: &Question) -> Vec<Block<'_>> {
    let title = question.title.as_deref().filter(|title| !title.is_empty());
    let title = title.map(|title| Block {
        attrs: Attrs::UNDERLINE,
        ..Block::new(String::new(), title)
    });
    let rest = [question.text.as_str(), ""].map(|text| Block::new(String::new(), text));
    title.into_iter().chain(rest).collect()
}

/// The label of the option of `question` numbered from 0 by `at`, behind its
/// number and tick.
fn option_label(question: &Question, at: usize) -> Block<'_> {
    let tick = match (question.multiple, question.is_toggled(at)) {
        (false, _) => "",
        (true, false) => "[ ] ",
        (true, true) => "[x] ",
    };
    Block::new(format!("{}. {tick}", at + 1), &question.choices[at].label)
}

/// The option of `question` numbered from 0 by `at`: its label, then its
/// description under it.
fn option_row(question: &Question, at: usize) -> Vec<Block<'_>> {
    let label = option_label(question, at);
    let indent = " ".repeat(text_width(&label.head));
    let description = question.choices[at]
        .description
        .as_deref()
        .filter(|text| !text.is_empty());
    let description = description.map(|text| Block::new(indent, text));
    std::iter::once(label).chain(description).collect()
}

/// `text`, which a person typed, behind the mark of the text row.
fn typed_text(text: &str) -> Block<'_> {
    Block {
        wrap: Wrap::Width,
        ..Block::new("> ".to_owned(), text)
    }
}

/// The text row of `question`, on which `entry` is typed.
fn text_row<'a>(question: &Question, entry: &'a LineEntry) -> Vec<Block<'a>> {
    let head = "> ".to_owned();
    vec![if !entry.text().is_empty() {
        typed_text(entry.text())
    } else if question.is_typing() {
        let stands_in = if question.choices.is_empty() {
            ""
        } else {
            MOVE_HERE
        };
        Block {
            attrs: Attrs::DIM,
            stands_in,
            ..Block::new(head, TYPE_HERE)
        }
    } else {
        Block {
            attrs: Attrs::DIM,
            ..Block::new(head, MOVE_HERE)
        }
    }]
}

/// How much the footer of a question needs to name a key, the most needed
/// first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Need {
    /// The way out.
    Leave,
    /// What Enter does.
    Enter,
    /// How to see the rest of it.
    Scroll,
    /// How to toggle an option.
    Toggle,
    /// How to move the highlight.
    Choose,
}

/// What a key does, and how much a footer needs to say so.
type Hint = (Need, String);

/// What the keys do in `question` while its row `highlighted` is, if one is,
/// and Enter `answers` it or does nothing, in a box that `scrolls` or not, in
/// the order its footer names them.
fn key_hints(
    question: &Question,
    highlighted: Option<usize>,
    answers: bool,
    scrolls: bool,
) -> Vec<Hint> {
    let options = question.choices.len();
    let on_option = highlighted.is_some_and(|at| at < options);
    let on_text = highlighted == Some(options);
    let toggles = question.multiple && on_option;
    let toggling = toggles.then(|| (Need::Toggle, "Space ticks".to_owned()));
    let choosing = match options {
        0 => None,
        options if options > 1 && !on_text => Some(format!("1-{options} choose")),
        _ => Some("Up/Down choose".to_owned()),
    };
    let enter = if question.multiple {
        "Enter reviews"
    } else {
        "Enter answers"
    };
    std::iter::once((Need::Leave, "Esc dismisses".to_owned()))
        .chain(answers.then(|| (Need::Enter, enter.to_owned())))
        .chain(toggling)
        .chain(choosing.map(|choosing| (Need::Choose, choosing)))
        .chain(scroll_hint(scrolls))
        .collect()
}

/// How to see the rest of a box that `scrolls`.
fn scroll_hint(scrolls: bool) -> Option<Hint> {
    scrolls.then(|| (Need::Scroll, "PgDn scrolls".to_owned()))
}

/// The footer that names all of `hints`.
fn joined(hints: &[Hint]) -> String {
    let texts: Vec<&str> = hints.iter().map(|(_, text)| text.as_str()).collect();
    texts.join(", ")
}

/// The footer that names `hints` in `cols` columns: without the least needed
/// ones when not all of them fit, and none cut.
fn footer(mut hints: Vec<Hint>, cols: usize) -> String {
    while text_width(&joined(&hints)) > cols {
        let least_needed = hints.iter().map(|&(need, _)| need).max();
        hints.retain(|&(need, _)| Some(need) != least_needed);
    }
    joined(&hints)
}

/// What a question's box shows and how its keys are named.
struct Page<'a> {
    /// Who asks.
    asker: &'a Asker,
    /// The question.
    question: &'a Question,
    /// What comes over the rows.
    prose: Vec<Block<'a>>,
    /// The rows of the question that can be highlighted.
    rows: Vec<Vec<Block<'a>>>,
    /// The footer it has in a box that scrolls or not, and then any other it
    /// may get at the same size.
    footers: fn(&Question, bool) -> Vec<Vec<Hint>>,
}

/// The footer of `question` in a box that `scrolls` or not, then those it has
/// with each row highlighted and something for Enter to answer with.
fn question_footers(question: &Question, scrolls: bool) -> Vec<Vec<Hint>> {
    let answers = question.answer().is_some();
    let rows = (0..=question.choices.len()).map(Some).chain([None]);
    std::iter::once((question.highlighted(), answers))
        .chain(rows.map(|row| (row, true)))
        .map(|(row, answers)| key_hints(question, row, answers, scrolls))
        .collect()
}

/// The footer of a summary in a box that `scrolls` or not.
fn summary_footers(_: &Question, scrolls: bool) -> Vec<Vec<Hint>> {
    let keys = [
        (Need::Leave, "Esc goes back".to_owned()),
        (Need::Enter, "Enter sends".to_owned()),
    ];
    vec![keys.into_iter().chain(scroll_hint(scrolls)).collect()]
}

/// Lays `question`, which `asker` asks, out on `screen` at `position`, in a
/// box that scrolls when it is too tall. `None` when the area is too small for
/// one, or has no room for the asker's id in the title. Its size is the same
/// whichever row is highlighted and whichever options are toggled.
pub(crate) fn lay_out_question(
    asker: &Asker,
    question: &Question,
    screen: Screen,
    position: BoxPosition,
) -> Option<Panel> {
    let options = (0..question.choices.len()).map(|at| option_row(question, at));
    let entry = question.entry.as_ref();
    let page = Page {
        asker,
        question,
        prose: prose(question),
        rows: options
            .chain(entry.map(|entry| text_row(question, entry)))
            .collect(),
        footers: question_footers,
    };
    page.lay_out(screen, position)
}

/// Lays the summary of `answer` to `question`, which `asker` asks, out as
/// [`lay_out_question`] does the question: what it asks, then the options
/// chosen, without their descriptions, and the text typed. The heading over
/// those is bold, as is all that flummux writes.
pub(crate) fn lay_out_summary(
    asker: &Asker,
    question: &Question,
    answer: &Answer,
    screen: Screen,
    position: BoxPosition,
) -> Option<Panel> {
    let heading = Block::new(ANSWER_HEADING.to_owned(), "");
    let chosen = answer.chosen.iter().map(|&at| usize::from(at));
    let page = Page {
        asker,
        question,
        prose: prose(question)
            .into_iter()
            .chain([heading])
            .chain(chosen.map(|at| option_label(question, at)))
            .chain(answer.text.as_deref().map(typed_text))
            .collect(),
        rows: Vec::new(),
        footers: summary_footers,
    };
    page.lay_out(screen, position)
}

impl Page<'_> {
    /// The columns its longest footer takes in a box that `scrolls` or not.
    fn widest_footer(&self, scrolls: bool) -> usize {
        let footers = (self.footers)(self.question, scrolls);
        let widths = footers.iter().map(|hints| text_width(&joined(hints)));
        widths.max().unwrap_or(0)
    }

    /// Lays it out on `screen` at `position`, in a box that scrolls when it is
    /// too tall. `None` when it does not fit, as [`lay_out_question`] says.
    fn lay_out(&self, screen: Screen, position: BoxPosition) -> Option<Panel> {
        let blocks = self.prose.iter().chain(self.rows.iter().flatten());
        let widest = blocks.map(Block::width).max().unwrap_or(0);
        let title = Content::framing(self.asker.title(usize::MAX), "");
        let lay = |scrolls: bool| {
            let widest = widest.max(self.widest_footer(scrolls) + LABEL_PADDING);
            let cols = text_cols(&title, widest, widest_box(screen, position))?;
            self.lay_out_at(cols, screen, position)
        };
        let panel = lay(false)?;
        if panel.lines() <= usize::from(panel.body_size().rows) {
            return Some(panel);
        }
        lay(true)
    }

    /// Lays it out as [`Page::lay_out`] does, with `cols` columns of text.
    fn lay_out_at(&self, cols: u16, screen: Screen, position: BoxPosition) -> Option<Panel> {
        let label_cols = usize::from(cols).saturating_sub(LABEL_PADDING);
        let title = self.asker.title(label_cols);
        if !self.asker.is_named_in(&title) {
            return None;
        }
        let (body, row_lines) = body_cells(self.question, &self.prose, &self.rows, cols);
        let in_sight = rows_in_sight(body.len(), screen, position)?;
        let footers = (self.footers)(self.question, in_sight < body.len());
        let hints = footers.into_iter().next().unwrap_or_default();
        let content = Content::framing(title, &footer(hints, label_cols));
        let caret = caret(self.question, &self.rows, body.len(), cols);
        let framed = frame(&content, cols, in_sight, screen, position)?;
        Some(framed.with_rows(body, row_lines, caret))
    }
}

/// The cells of `prose` and then `rows` of `question`, a row for each line,
/// in a box of `cols` columns, and which lines each of `rows` takes.
fn body_cells(
    question: &Question,
    prose: &[Block<'_>],
    rows: &[Vec<Block<'_>>],
    cols: u16,
) -> (Vec<Vec<Cell>>, Vec<Range<usize>>) {
    let mut body: Vec<Vec<Cell>> = Vec::new();
    for block in prose {
        body.extend(block.cells(cols, false));
    }
    let mut row_lines = Vec::new();
    for (at, row) in rows.iter().enumerate() {
        let first = body.len();
        for block in row {
            body.extend(block.cells(cols, question.highlighted() == Some(at)));
        }
        row_lines.push(first..body.len());
    }
    (body, row_lines)
}

/// Where the cursor is while text is typed on the last of `rows`, in a body
/// of `lines` lines of `cols` columns.
fn caret(
    question: &Question,
    rows: &[Vec<Block<'_>>],
    lines: usize,
    cols: u16,
) -> Option<(usize, u16)> {
    let row = rows.last()?.last().filter(|_| question.is_typing())?;
    let drawn = row.lines(cols);
    let (after, last) = if question.entry.as_ref()?.text().is_empty() {
        (drawn.len(), "")
    } else {
        (1, drawn.last()?.as_str())
    };
    let col = text_width(&row.head) + text_width(last);
    Some((lines.checked_sub(after)?, u16::try_from(col).ok()?))
}

#[cfg(test)]
mod tests {
    use flummux_config::BoxPosition;
    use flummux_protocol::{Attrs, CellWidth, Size};

    use super::super::tests::{at, snapshot, text};
    use super::super::{Grid, Look, View, compose, overlay_float};
    use super::*;
    use crate::command::{Choice, QuestionText};
    use crate::floating::question::tests::{DOWN, UP, asks, colours};
    use crate::floating::{Asker, Question, Scroll};
    use crate::keys::{Key, KeyCode, Mods};

    const SIZE: Size = Size { cols: 60, rows: 20 };
    /// The key `1`.
    const ONE: Key = Key {
        code: KeyCode::Char('1'),
        mods: Mods {
            ctrl: false,
            meta: false,
            shift: false,
        },
    };

    /// `question` drawn on a client of `size`, and its box's first column and
    /// row.
    fn drawn(question: &Question, size: Size) -> (Grid, u16, u16) {
        let panel = centred(question, size).expect("fits");
        let mut g = compose(size, &View::single(snapshot(size, &[])), &Look::default());
        overlay_float(&mut g, &panel, &Look::default());
        (g, panel.rect.col, panel.rect.row)
    }

    /// The rows of the box `question` is drawn in on a client of `size`.
    fn rows(question: &Question, size: Size) -> Vec<String> {
        let (g, _, _) = drawn(question, size);
        let rows = (0..size.rows).map(|row| text(&g, row).trim().to_owned());
        rows.filter(|row| !row.is_empty()).collect()
    }

    fn new(text: &QuestionText) -> Question {
        Question::new(text).expect("within limits")
    }

    fn described() -> QuestionText {
        QuestionText {
            title: Some("Deploy".to_owned()),
            text: "Where should it go?".to_owned(),
            options: vec![
                Choice {
                    label: "staging".to_owned(),
                    description: Some("safe to break\nreset nightly".to_owned()),
                },
                Choice {
                    label: "production".to_owned(),
                    description: Some(String::new()),
                },
            ],
            multiple: false,
            allow_text: true,
        }
    }

    #[test]
    fn a_question_is_titled_numbered_and_indented() {
        let mut question = new(&described());
        assert_eq!(
            rows(&question, SIZE),
            [
                "╭─ agent 0 claude asks ──────────────────────────╮",
                "│ Deploy                                         │",
                "│ Where should it go?                            │",
                "│                                                │",
                "│ 1. staging                                     │",
                "│    safe to break                               │",
                "│    reset nightly                               │",
                "│ 2. production                                  │",
                "│ > move here to type an answer                  │",
                "╰─ Esc dismisses, 1-2 choose ────────────────────╯",
            ]
        );
        question.press(DOWN);
        let (g, col, row) = drawn(&question, SIZE);
        for line in 1..=8 {
            let whole = (col + 2..col + 48)
                .all(|col| at(&g, row + line, col).attrs.contains(Attrs::REVERSE));
            let any =
                (0..SIZE.cols).any(|col| at(&g, row + line, col).attrs.contains(Attrs::REVERSE));
            assert_eq!(
                (whole, any),
                ((4..=6).contains(&line), (4..=6).contains(&line)),
                "{line}"
            );
        }
        assert!(!g.cursor.visible);
    }

    /// `asked` with a text of 30 lines.
    fn tall(asked: QuestionText) -> QuestionText {
        QuestionText {
            text: ["x"; 30].join("\n"),
            ..asked
        }
    }

    /// The footer of the box `question` is drawn in on a client of `cols`
    /// columns and 20 rows.
    fn footer_of(question: &Question, cols: u16) -> String {
        let shown = rows(question, Size::new(cols, 20));
        let edge = shown.last().expect("a box");
        edge.trim_matches(['╰', '─', '╯', ' ']).to_owned()
    }

    #[test]
    fn a_footer_leaves_out_whole_the_keys_that_do_not_fit() {
        let end = "Esc dismisses";
        let one = (colours(false, true), "Enter answers");
        let several = (colours(true, true), "Enter reviews, Space ticks");
        for (asked, keys) in [one, several] {
            let enter = format!("{end}, {}", &keys[.."Enter answers".len()]);
            for (asked, scrolls) in [(asked.clone(), ""), (tall(asked), ", PgDn scrolls")] {
                let mut question = new(&asked);
                question.press(ONE);
                let shown = format!("{end}, {keys}, 1-3 choose{scrolls}");
                let expected = [end, &enter, &shown];
                let footers = [24, 40, 80].map(|cols| footer_of(&question, cols));
                assert_eq!(footers, expected);
            }
        }
    }

    #[test]
    fn a_footer_gives_up_choosing_then_toggling_then_scrolling() {
        let mut question = new(&tall(colours(true, true)));
        question.press(ONE);
        let hints = "Esc dismisses, Enter reviews, Space ticks, 1-3 choose, PgDn scrolls";
        let (all, no_choosing) = (hints.len(), hints.len() - ", 1-3 choose".len());
        let no_toggling = no_choosing - ", Space ticks".len();
        for (room, shown) in [
            (all, hints),
            (
                all - 1,
                "Esc dismisses, Enter reviews, Space ticks, PgDn scrolls",
            ),
            (
                no_choosing - 1,
                "Esc dismisses, Enter reviews, PgDn scrolls",
            ),
            (no_toggling - 1, "Esc dismisses, Enter reviews"),
        ] {
            let cols = u16::try_from(room).expect("few") + 8;
            assert_eq!(footer_of(&question, cols), shown);
        }
    }

    #[test]
    fn every_footer_fits_80_columns_whole() {
        for labels in [&["a"] as &[&str], &["a"; 9]] {
            let mut question = new(&tall(QuestionText {
                multiple: true,
                allow_text: true,
                ..asks(labels)
            }));
            question.press(ONE);
            for _ in 0..=labels.len() {
                assert!(footer_of(&question, 80).contains("Enter reviews"));
                assert_eq!(footer_of(&question, 80), footer_of(&question, 200));
                question.press(DOWN);
            }
        }
    }

    /// Asserts the footers of `question` on clients of 40 and 80 columns.
    #[track_caller]
    fn assert_footers(question: &Question, narrow: &str, wide: &str) {
        let footers = [40, 80].map(|cols| footer_of(question, cols));
        assert_eq!(footers, [narrow, wide]);
    }

    #[test]
    fn a_footer_of_several_answers_names_only_the_keys_that_work() {
        let mut question = new(&colours(true, true));
        let choose = "Esc dismisses, 1-3 choose";
        assert_footers(&question, choose, choose);
        question.press(DOWN);
        let option = "Esc dismisses, Space ticks, 1-3 choose";
        assert_footers(&question, "Esc dismisses, Space ticks", option);
        question.press(ONE);
        let enter = "Esc dismisses, Enter reviews";
        let ticked = "Esc dismisses, Enter reviews, Space ticks, 1-3 choose";
        assert_footers(&question, enter, ticked);
        question.press(UP);
        let typing = "Esc dismisses, Enter reviews, Up/Down choose";
        assert_footers(&question, enter, typing);
        question.press(DOWN);
        question.press(ONE);
        assert_footers(&question, "Esc dismisses, Space ticks", option);
        question.press(UP);
        let empty = "Esc dismisses, Up/Down choose";
        assert_footers(&question, empty, empty);
        question.paste(b"x");
        assert_footers(&question, enter, typing);
    }

    #[test]
    fn a_footer_of_one_answer_names_only_the_keys_that_work() {
        let mut question = new(&colours(false, true));
        let choose = "Esc dismisses, 1-3 choose";
        assert_footers(&question, choose, choose);
        question.press(DOWN);
        let enter = "Esc dismisses, Enter answers";
        let option = "Esc dismisses, Enter answers, 1-3 choose";
        assert_footers(&question, enter, option);
        question.press(UP);
        let empty = "Esc dismisses, Up/Down choose";
        assert_footers(&question, empty, empty);
        question.paste(b"x");
        let typing = "Esc dismisses, Enter answers, Up/Down choose";
        assert_footers(&question, enter, typing);
        let mut text = new(&asks(&[]));
        assert_footers(&text, "Esc dismisses", "Esc dismisses");
        text.paste(b"x");
        assert_footers(&text, enter, enter);
    }

    #[test]
    fn the_box_keeps_its_size_as_the_highlight_moves() {
        for labels in [&["a"] as &[&str], &["a"; 3]] {
            for multiple in [false, true] {
                for size in [(24, 9), (24, 40), (40, 40), (60, 12), (80, 40)] {
                    let size = Size::new(size.0, size.1);
                    let mut question = new(&QuestionText {
                        multiple,
                        allow_text: true,
                        ..asks(labels)
                    });
                    let before = centred(&question, size).expect("fits").rect;
                    for _ in 0..=labels.len() {
                        question.press(DOWN);
                        let panel = centred(&question, size).expect("fits");
                        assert_eq!(panel.rect, before, "{size:?}");
                    }
                    for key in [DOWN, ONE, ONE] {
                        question.press(key);
                        let panel = centred(&question, size).expect("fits");
                        assert_eq!(panel.rect, before, "{size:?}, Enter comes and goes");
                    }
                }
            }
        }
    }

    #[test]
    fn the_smallest_box_says_how_to_be_rid_of_it() {
        let least = rows(&new(&tall(colours(true, true))), Size::new(24, 5));
        assert_eq!(least[0], "╭─ agent 0 cl… asks ─╮");
        assert_eq!(least[4], "╰─ Esc dismisses ────╯");
    }

    #[test]
    fn a_footer_names_the_digits_there_are_options_for() {
        let with = |labels: &[&str]| QuestionText {
            allow_text: true,
            ..asks(labels)
        };
        for (labels, choosing) in [
            (&[] as &[&str], ""),
            (&["a"], ", Up/Down choose"),
            (&["a"; 2], ", 1-2 choose"),
            (&["a"; 9], ", 1-9 choose"),
        ] {
            let expected = format!("Esc dismisses{choosing}");
            assert_eq!(footer_of(&new(&with(labels)), 80), expected);
        }
    }

    #[test]
    fn the_text_row_says_to_move_to_it_first() {
        let mut question = new(&colours(false, true));
        let row = |question: &Question| rows(question, SIZE)[6].clone();
        assert!(row(&question).starts_with("│ > move here to type an answer "));
        question.press(UP);
        assert!(row(&question).starts_with("│ > type an answer "));
        let (g, col, line) = drawn(&question, SIZE);
        assert!(g.cursor.visible);
        assert_eq!((g.cursor.col, g.cursor.row), (col + 2 + 2, line + 6));
        assert!(at(&g, line + 6, col + 4).attrs.contains(Attrs::DIM));
        question.paste(b"x");
        assert!(row(&question).starts_with("│ > x  "));
        question.press(UP);
        assert!(row(&question).starts_with("│ > x  "));
        let bare = new(&asks(&[]));
        assert!(rows(&bare, SIZE)[3].starts_with("│ > type an answer "));
    }

    /// The lines `line 0` to `line 29`, a blank line and an option.
    fn thirty_lines() -> Question {
        let lines: Vec<String> = (0..30).map(|n| format!("line {n}")).collect();
        new(&QuestionText {
            text: lines.join("\n"),
            ..asks(&["a"])
        })
    }

    /// `question` laid out in the middle of a client of `size`, if it fits.
    fn centred(question: &Question, size: Size) -> Option<Panel> {
        let asker = Asker::new("agent 0", "claude", None);
        lay_out_question(&asker, question, size.into(), BoxPosition::Center)
    }

    /// The lines of `question` in sight on a client of `size`, scrolled as
    /// `scroll` says.
    fn window(question: &Question, size: Size, scroll: Scroll) -> Vec<String> {
        let mut panel = centred(question, size).expect("fits");
        panel.scroll_to(scroll);
        let mut g = compose(size, &View::single(snapshot(size, &[])), &Look::default());
        overlay_float(&mut g, &panel, &Look::default());
        let rows = panel.rect.row + 1..panel.rect.bottom() - 1;
        let edge = |c: char| c == '│' || c == ' ';
        rows.map(|row| text(&g, row).trim_matches(edge).to_owned())
            .collect()
    }

    #[test]
    fn a_tall_question_shows_a_window_of_its_lines() {
        let size = Size::new(80, 12);
        let question = thirty_lines();
        let panel = centred(&question, size).unwrap();
        assert_eq!((panel.lines(), panel.rect.rows), (32, 12));
        let (total, rows) = (panel.lines(), usize::from(panel.body_size().rows));
        let mut scroll = Scroll::default();
        for (lines, top) in [(0, 0), (3, 3), (17, 20), (-1, 19), (-100, 0)] {
            scroll.by(lines, total, rows);
            let expected: Vec<String> = (top..top + 10).map(|n| format!("line {n}")).collect();
            assert_eq!(window(&question, size, scroll), expected, "by {lines}");
        }
        scroll.by(100, total, rows);
        let end = window(&question, size, scroll);
        assert_eq!((&*end[0], &*end[9]), ("line 22", "1. a"));
    }

    #[test]
    fn a_question_that_fits_never_scrolls() {
        let size = Size::new(80, 24);
        let panel = centred(&new(&asks(&["a"])), size).unwrap();
        assert_eq!((panel.lines(), panel.body_size().rows), (3, 3));
        let mut scroll = Scroll::default();
        scroll.by(5, panel.lines(), 3);
        assert_eq!(scroll, Scroll { top: 0 });
        scroll.reveal(2, panel.lines(), 3);
        assert_eq!(scroll, Scroll { top: 0 });
    }

    #[test]
    fn a_resize_keeps_the_revealed_line_in_view() {
        let question = thirty_lines();
        let mut scroll = Scroll::default();
        for (rows, top) in [(24, 0), (12, 11), (5, 18), (24, 10), (34, 0)] {
            let size = Size::new(80, rows);
            let panel = centred(&question, size).unwrap();
            scroll.reveal(20, panel.lines(), usize::from(panel.body_size().rows));
            assert_eq!(scroll, Scroll { top }, "{rows} rows");
            let shown = window(&question, size, scroll);
            assert!(shown.contains(&"line 20".to_owned()), "{shown:?}");
        }
        scroll.by(100, 32, 10);
        scroll.reveal(4, 32, 10);
        assert_eq!(scroll, Scroll { top: 4 }, "up to a line above");
    }

    #[test]
    fn a_question_has_a_least_screen() {
        let shows = |cols, rows| {
            [thirty_lines(), new(&asks(&["a"]))]
                .map(|question| centred(&question, Size::new(cols, rows)).is_some())
        };
        assert_eq!(shows(24, 5), [true, true]);
        assert_eq!(shows(23, 24), [false, false]);
        assert_eq!(shows(80, 4), [false, false]);
    }

    #[test]
    fn several_answers_have_boxes_to_tick() {
        let mut question = new(&colours(true, false));
        question.press(Key {
            code: KeyCode::Char('2'),
            mods: Mods::default(),
        });
        let shown = rows(&question, SIZE);
        assert!(shown[3].starts_with("│ 1. [ ] red "), "{shown:#?}");
        assert!(shown[4].starts_with("│ 2. [x] green "), "{shown:#?}");
    }

    #[test]
    fn a_label_cannot_pass_for_another_option() {
        let label = "red                 2. green";
        let mut asked = asks(&[label, "\u{301}中文中文中文中文"]);
        asked.options[0].description = Some("2. blue\n1. x".to_owned());
        let shown = rows(&new(&asked), Size::new(24, 20));
        let options: Vec<&str> = shown[3..shown.len() - 1]
            .iter()
            .map(|row| row.trim_start_matches("│ "))
            .collect();
        let numbered = |row: &&&str| !row.starts_with("   ");
        assert_eq!(options.iter().filter(numbered).count(), 2, "{shown:#?}");
        assert!(options.last().unwrap().starts_with("   "), "wrapped");
    }

    #[test]
    fn only_flummux_s_own_marks_are_bold() {
        let imitates = QuestionText {
            title: Some("1. yes".to_owned()),
            text: "1. yes\n> no".to_owned(),
            ..colours(true, true)
        };
        let (g, col, row) = drawn(&new(&imitates), SIZE);
        let bold = |line: u16| {
            let cells = (col + 2..SIZE.cols).map(|col| at(&g, row + line, col));
            let bold = cells.filter(|cell| cell.attrs.contains(Attrs::BOLD));
            bold.map(|cell| cell.ch).collect::<String>()
        };
        let marks: Vec<String> = (1..=8).map(bold).collect();
        assert_eq!(
            marks,
            ["", "", "", "", "1. [ ] ", "2. [ ] ", "3. [ ] ", "> "]
        );
    }

    #[test]
    fn the_cursor_follows_the_text_typed() {
        let mut question = new(&colours(false, true));
        question.press(UP);
        question.paste(b"ab ");
        let (g, col, row) = drawn(&question, SIZE);
        assert!(g.cursor.visible);
        assert_eq!((g.cursor.col, g.cursor.row), (col + 2 + 2 + 3, row + 6));
        question.paste("w".repeat(20).as_bytes());
        let (g, col, row) = drawn(&question, Size::new(24, 20));
        assert_eq!((g.cursor.col, g.cursor.row), (col + 2 + 2 + 7, row + 7));
    }

    /// A flag, an emoji with a skin tone and a family, each as a terminal
    /// sends it, then as a box shows it and the columns that takes.
    const EMOJI: [(&str, &str, u16); 3] = [
        ("🇫🇷", "🇫🇷", 2),
        ("👍🏽", "👍🏽", 2),
        ("👨\u{200d}👩\u{200d}👧", "👨\u{FFFD}👩\u{FFFD}👧", 8),
    ];

    /// The text of each line of the body of `panel`, marks included, drawn on
    /// a client of `size`. Each must end at the frame.
    #[track_caller]
    fn body_lines(panel: &Panel, size: Size) -> Vec<String> {
        let mut g = compose(size, &View::single(snapshot(size, &[])), &Look::default());
        overlay_float(&mut g, panel, &Look::default());
        let rect = panel.rect;
        let line = |row| {
            assert_eq!(at(&g, row, rect.right() - 1).ch, '│', "{row}");
            let cells = (rect.col + 2..rect.right() - 2).map(|col| at(&g, row, col));
            let cells = cells.filter(|cell| cell.width != CellWidth::WideSpacer);
            let chars =
                cells.flat_map(|cell| [cell.ch].into_iter().chain(cell.zerowidth.iter().copied()));
            chars.collect::<String>().trim_end().to_owned()
        };
        (rect.row + 1..rect.bottom() - 1).map(line).collect()
    }

    #[test]
    fn a_box_is_as_wide_as_the_emoji_it_shows() {
        let size = Size::new(120, 20);
        let asker = Asker::new("agent 0", "", None);
        for (emoji, shown, cols) in EMOJI {
            let mut text = asks(&[&emoji.repeat(usize::from(80 / cols))]);
            text.multiple = true;
            let mut question = new(&text);
            question.press(ONE);
            let answer = Answer {
                chosen: vec![0],
                text: Some("🇫🇷👍🏽".to_owned()),
            };
            let position = BoxPosition::Center;
            let summary = lay_out_summary(&asker, &question, &answer, size.into(), position);
            let summary = summary.expect("fits");
            let shows = body_lines(&summary, size);
            assert_eq!(shows.last().unwrap(), "> 🇫🇷👍🏽");
            for panel in [centred(&question, size).expect("fits"), summary] {
                let label = format!("1. [x] {}", shown.repeat(usize::from(80 / cols)));
                let lines = body_lines(&panel, size);
                assert!(lines.contains(&label), "{lines:#?}");
                assert_eq!(panel.rect.cols, 2 + 7 + 80 + 2, "{emoji}");
            }
        }
    }

    #[test]
    fn no_line_breaks_inside_an_emoji() {
        let size = Size::new(24, 40);
        for (emoji, shown, _) in EMOJI {
            let question = new(&asks(&[&emoji.repeat(15)]));
            let lines = body_lines(&centred(&question, size).expect("fits"), size);
            let label: Vec<&str> = lines[2..].iter().map(|line| &line[3..]).collect();
            assert!(label.len() > 1, "{lines:#?}");
            assert_eq!(label.concat(), shown.repeat(15));
            let starts = |line: &&str| line.starts_with(['🇫', '👍', '👨', '👩', '👧', '\u{FFFD}']);
            assert!(label.iter().all(starts), "{lines:#?}");
        }
    }

    #[test]
    fn the_cursor_stands_after_an_emoji_typed() {
        for (emoji, cols) in [("🇫🇷", 2), ("👍🏽", 2), ("👨\u{200d}👩\u{200d}👧", 6)]
        {
            let mut question = new(&asks(&[]));
            question.paste(emoji.as_bytes());
            let (g, col, _) = drawn(&question, SIZE);
            assert_eq!(g.cursor.col, col + 2 + 2 + cols, "{emoji}");
            question.paste(emoji.repeat(9).as_bytes());
            let (g, col, row) = drawn(&question, Size::new(24, 20));
            let (last, end) = (g.cursor.row, g.cursor.col);
            assert!(last > row + 3, "wrapped");
            assert_eq!(at(&g, last, end).ch, ' ');
            assert_eq!(at(&g, last, end - 1).width, CellWidth::WideSpacer);
            assert!(end > col + 4);
        }
    }

    #[test]
    fn the_narrowest_question_shows_all_of_its_text() {
        let label = "中文 one e\u{301} two three four five six seven";
        let asked = QuestionText {
            text: "a word verylongwordthatmustbreak".to_owned(),
            ..asks(&[label; 9])
        };
        let shown = rows(&new(&asked), Size::new(24, 80));
        let body: String = shown
            .concat()
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect();
        assert_eq!(body.matches("中文").count(), 9, "{shown:#?}");
        assert!(body.contains("verylongwordthatmustbreak"), "{shown:#?}");
        assert_eq!(body.matches("seven").count(), 9);
    }
}
