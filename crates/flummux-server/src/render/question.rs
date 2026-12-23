//! A question's box: its title and text, then its numbered options and the
//! row its answer is typed on.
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
use crate::floating::{Asker, Content, LineEntry, Question, Screen};
use crate::format::Span;

/// What stands on the text row while it is highlighted and nothing is typed
/// there.
const TYPE_HERE: &str = "type an answer";
/// What stands there while it is not highlighted, so that keys are not text.
const MOVE_HERE: &str = "move here to type an answer";
/// What separates the keys a footer names.
const FOOTER_GAP: &str = ", ";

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
}

impl<'a> Block<'a> {
    /// `text`, plain, behind `head`.
    fn new(head: String, text: &'a str) -> Block<'a> {
        Block {
            head,
            text,
            attrs: Attrs::EMPTY,
            wrap: Wrap::Words,
        }
    }

    /// The columns it takes on lines of any length.
    fn width(&self) -> usize {
        let widest = self.text.split('\n').map(text_width).max();
        text_width(&self.head) + widest.unwrap_or(0)
    }

    /// Its text broken into lines, in a box of `cols` columns.
    fn lines(&self, cols: u16) -> Vec<String> {
        let indent = u16::try_from(text_width(&self.head)).unwrap_or(cols);
        wrap(self.text, cols.saturating_sub(indent), self.wrap)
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

/// The option of `question` numbered from 0 by `at`: its label, then its
/// description under it.
fn option_row(question: &Question, at: usize) -> Vec<Block<'_>> {
    let choice = &question.choices[at];
    let tick = match (question.multiple, question.is_toggled(at)) {
        (false, _) => "",
        (true, false) => "[ ] ",
        (true, true) => "[x] ",
    };
    let head = format!("{}. {tick}", at + 1);
    let indent = " ".repeat(text_width(&head));
    let description = choice
        .description
        .as_deref()
        .filter(|text| !text.is_empty());
    let description = description.map(|text| Block::new(indent, text));
    std::iter::once(Block::new(head, &choice.label))
        .chain(description)
        .collect()
}

/// The text row of `question`, on which `entry` is typed.
fn text_row<'a>(question: &Question, entry: &'a LineEntry) -> Vec<Block<'a>> {
    let head = "> ".to_owned();
    let hint = if question.is_typing() {
        TYPE_HERE
    } else {
        MOVE_HERE
    };
    vec![if entry.text().is_empty() {
        Block {
            attrs: Attrs::DIM,
            ..Block::new(head, hint)
        }
    } else {
        Block {
            wrap: Wrap::Width,
            ..Block::new(head, entry.text())
        }
    }]
}

/// What the keys of `question` do, in a box that `scrolls` or not, the most
/// needed first.
fn key_hints(question: &Question, scrolls: bool) -> Vec<String> {
    let choosing = match question.choices.len() {
        0 => None,
        1 => Some("Up/Down choose".to_owned()),
        last => Some(format!("Up/Down or 1-{last} choose")),
    };
    let toggling = question.multiple.then(|| "Space toggles".to_owned());
    let scrolling = scrolls.then(|| "PgUp/PgDn scroll".to_owned());
    ["Esc dismisses", "Enter answers"]
        .map(str::to_owned)
        .into_iter()
        .chain(choosing)
        .chain(toggling)
        .chain(scrolling)
        .collect()
}

/// The first of `hints`, as many as fit whole in `cols` columns.
fn footer(mut hints: Vec<String>, cols: usize) -> String {
    while text_width(&hints.join(FOOTER_GAP)) > cols {
        hints.pop();
    }
    hints.join(FOOTER_GAP)
}

/// Lays `question`, which `asker` asks, out on `screen` at `position`, in a
/// box that scrolls when it is too tall. `None` when the area is too small for
/// one, or has no room for the asker's id in the title.
pub(crate) fn lay_out_question(
    asker: &Asker,
    question: &Question,
    screen: Screen,
    position: BoxPosition,
) -> Option<Panel> {
    let prose = prose(question);
    let options = (0..question.choices.len()).map(|at| option_row(question, at));
    let entry = question.entry.as_ref();
    let rows: Vec<Vec<Block<'_>>> = options
        .chain(entry.map(|entry| text_row(question, entry)))
        .collect();
    let widths = prose.iter().chain(rows.iter().flatten()).map(Block::width);
    let widest = widths.max().unwrap_or(0);
    let lay = |hints: Vec<String>| {
        let whole = Content::framing(asker.title(usize::MAX), &hints.join(FOOTER_GAP));
        let cols = text_cols(&whole, widest, widest_box(screen, position))?;
        let label_cols = usize::from(cols).saturating_sub(LABEL_PADDING);
        let title = asker.title(label_cols);
        if !asker.is_named_in(&title) {
            return None;
        }
        let (body, row_lines) = body_cells(question, &prose, &rows, cols);
        let in_sight = rows_in_sight(body.len(), screen, position)?;
        let hints = key_hints(question, in_sight < body.len());
        let content = Content::framing(title, &footer(hints, label_cols));
        let caret = caret(question, &rows, body.len(), cols);
        let framed = frame(&content, cols, in_sight, screen, position)?;
        Some(framed.with_rows(body, row_lines, caret))
    };
    let panel = lay(key_hints(question, false))?;
    if panel.lines() <= usize::from(panel.body_size().rows) {
        return Some(panel);
    }
    lay(key_hints(question, true))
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
    let typed = question.entry.as_ref()?.text();
    let last = if typed.is_empty() {
        String::new()
    } else {
        row.lines(cols).pop()?
    };
    let col = text_width(&row.head) + text_width(&last);
    Some((lines.checked_sub(1)?, u16::try_from(col).ok()?))
}

#[cfg(test)]
mod tests {
    use flummux_config::BoxPosition;
    use flummux_protocol::{Attrs, Size};

    use super::super::tests::{at, snapshot, text};
    use super::super::{Grid, Look, View, compose, overlay_float};
    use super::*;
    use crate::command::{Choice, QuestionText};
    use crate::floating::question::tests::{DOWN, UP, asks, colours};
    use crate::floating::{Asker, Question, Scroll};
    use crate::keys::{Key, KeyCode, Mods};

    const SIZE: Size = Size { cols: 60, rows: 20 };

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
                "╭─ agent 0 claude asks ─────────────────────────────────╮",
                "│ Deploy                                                │",
                "│ Where should it go?                                   │",
                "│                                                       │",
                "│ 1. staging                                            │",
                "│    safe to break                                      │",
                "│    reset nightly                                      │",
                "│ 2. production                                         │",
                "│ > move here to type an answer                         │",
                "╰─ Esc dismisses, Enter answers, Up/Down or 1-2 choose ─╯",
            ]
        );
        question.press(DOWN);
        let (g, col, row) = drawn(&question, SIZE);
        for line in 1..=8 {
            let whole = (col + 2..col + 55)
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

    /// The footer of the box `asked` is drawn in on a client of `cols` columns
    /// and 20 rows.
    fn footer_at(asked: &QuestionText, cols: u16) -> String {
        let shown = rows(&new(asked), Size::new(cols, 20));
        let edge = shown.last().expect("a box");
        edge.trim_matches(['╰', '─', '╯', ' ']).to_owned()
    }

    #[test]
    fn a_footer_leaves_out_whole_the_keys_that_do_not_fit() {
        let end = "Esc dismisses";
        let answer = "Esc dismisses, Enter answers";
        let choose = "Esc dismisses, Enter answers, Up/Down or 1-3 choose";
        let toggle = "Esc dismisses, Enter answers, Up/Down or 1-3 choose, Space toggles";
        let scroll = "Esc dismisses, Enter answers, Up/Down or 1-3 choose, PgUp/PgDn scroll";
        let one = colours(false, true);
        let several = colours(true, true);
        for (asked, expected) in [
            (one.clone(), [end, answer, choose]),
            (several.clone(), [end, answer, toggle]),
            (tall(one), [end, answer, scroll]),
            (tall(several.clone()), [end, answer, toggle]),
        ] {
            let shown = [24, 40, 80].map(|cols| footer_at(&asked, cols));
            assert_eq!(shown, expected, "{asked:?}");
        }
        let all = format!("{toggle}, PgUp/PgDn scroll");
        assert_eq!(footer_at(&tall(several), 120), all);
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
            (&["a"; 2], ", Up/Down or 1-2 choose"),
            (&["a"; 9], ", Up/Down or 1-9 choose"),
        ] {
            let expected = format!("Esc dismisses, Enter answers{choosing}");
            assert_eq!(footer_at(&with(labels), 80), expected);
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
