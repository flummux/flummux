//! The server's own text laid out as cells: the status bar, messages, boxes
//! and trees.
//!
//! [`clusters`] alone decides which characters share a cell and how many
//! columns they take, by the rule panes use ([`joined_width`]), so what is
//! measured is what is laid out.

mod wrap;

use std::iter::repeat_n;

use flummux_protocol::{Cell, CellWidth, MAX_ZEROWIDTH};

use super::BorderStyle;
use crate::format::Span;
use crate::model::is_hidden;
use crate::screen::{char_width, joined_width};

pub(crate) use wrap::{Wrap, wrap};

/// Characters of a text that share a cell: one that takes columns and the
/// characters that join it, or the combining marks that start a text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cluster<'t> {
    /// The characters, as the text has them.
    pub(crate) text: &'t str,
    /// The columns they take: 0 only for marks that start a text.
    pub(crate) width: usize,
}

/// The clusters of `text`, in order. Their texts, joined, are `text`.
pub(crate) fn clusters(text: &str) -> impl Iterator<Item = Cluster<'_>> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let mut width = columns(rest.chars().next()?);
        let mut end = rest.len();
        for (at, c) in rest.char_indices().skip(1) {
            let Some(joined) = width_with(&rest[..at], width, c) else {
                end = at;
                break;
            };
            width = joined;
        }
        let (text, tail) = rest.split_at(end);
        rest = tail;
        Some(Cluster { text, width })
    })
}

/// The columns `cluster`, now `width` columns wide, takes with `c` in it, or
/// `None` if `c` starts a cluster of its own. A hidden character always does,
/// since it shows as a character that joins nothing, and marks that start a
/// text are joined only by more of them.
fn width_with(cluster: &str, width: usize, c: char) -> Option<usize> {
    if is_hidden(c) {
        return None;
    }
    if width == 0 {
        return (char_width(c) == 0).then_some(0);
    }
    joined_width(cluster.chars().map(shown_char), width, c)
}

/// The columns `c` takes in a row of text: a hidden character shows as a
/// space or U+FFFD (see [`shown_char`]), so it takes one.
fn columns(c: char) -> usize {
    if is_hidden(c) { 1 } else { char_width(c) }
}

/// What a row of text shows for `c`: a control character, which a terminal
/// would act on, as a space; a bidi formatting or zero-width character,
/// which can make one text look like another, as U+FFFD, as a floating box
/// marks it; anything else as itself.
fn shown_char(c: char) -> char {
    if c.is_control() {
        ' '
    } else if is_hidden(c) {
        '\u{FFFD}'
    } else {
        c
    }
}

/// The columns `text` takes on a row that has room for all of it. A control
/// character counts 1, as it shows as a space.
pub(crate) fn text_width(text: &str) -> usize {
    clusters(text).map(|cluster| cluster.width).sum()
}

/// The cells of `text` in the default colours on a row of `cols` columns,
/// laid out as [`styled_cells`] does and padded with blanks to exactly
/// `cols` cells.
pub(crate) fn padded_row(text: &str, cols: u16) -> Vec<Cell> {
    let mut cells = Vec::with_capacity(usize::from(cols));
    push_text(&mut cells, text, cols, BorderStyle::PLAIN);
    cells.resize(usize::from(cols), Cell::blank());
    cells
}

/// The cells of `spans` laid out one after another on a row of `cols`
/// columns, each cell in the colours and attributes of its span, and none
/// past the row. A wide cluster takes a `Wide` cell and its spacer, and
/// one that would straddle the end of the row leaves a space there. Control
/// characters, which a terminal would act on, show as spaces, and bidi
/// formatting and zero-width characters show as U+FFFD. The characters of a
/// cluster share its cell, but no cluster reaches from one span into the next:
/// there only the combining marks that start a span join the cell before it,
/// and they do not widen it. Marks with no cell before them are dropped, and
/// once a cluster has been cut off the row, nothing after it is laid out, so
/// no later mark joins an earlier cell.
pub(crate) fn styled_cells(spans: &[Span], cols: u16) -> Vec<Cell> {
    let mut cells = Vec::new();
    for span in spans {
        if !push_text(&mut cells, &span.text, cols, span.style) {
            break;
        }
    }
    cells
}

/// Lays `text` out in `style` after `cells`, on a row of `cols` columns.
/// Returns whether all of it fitted: it stops at the first cluster wider
/// than the columns left, and fills those with spaces.
fn push_text(cells: &mut Vec<Cell>, text: &str, cols: u16, style: BorderStyle) -> bool {
    for cluster in clusters(text) {
        let left = usize::from(cols).saturating_sub(cells.len());
        if cluster.width > left {
            cells.extend(repeat_n(style.cell(' '), left));
            return false;
        }
        let mut chars = cluster.text.chars();
        if cluster.width > 0
            && let Some(first) = chars.next()
        {
            push_char(cells, shown_char(first), cluster.width, style);
        }
        add_marks(cells, chars.as_str());
    }
    true
}

/// Adds the cell of `ch`, which takes `width` columns, in `style`, and the
/// spacer of a wide one.
fn push_char(cells: &mut Vec<Cell>, ch: char, width: usize, style: BorderStyle) {
    let mut cell = style.cell(ch);
    if width < 2 {
        cells.push(cell);
        return;
    }
    cell.width = CellWidth::Wide;
    let mut spacer = style.cell(' ');
    spacer.width = CellWidth::WideSpacer;
    cells.extend([cell, spacer]);
}

/// Adds `marks` to the last cell that is not a wide character's spacer,
/// while it holds fewer than [`MAX_ZEROWIDTH`]; the rest are dropped, as all
/// are when there is no such cell.
fn add_marks(cells: &mut [Cell], marks: &str) {
    let last = cells
        .iter_mut()
        .rev()
        .find(|cell| cell.width != CellWidth::WideSpacer);
    if let Some(cell) = last {
        let room = MAX_ZEROWIDTH.saturating_sub(cell.zerowidth.len());
        for mark in marks.chars().take(room) {
            cell.zerowidth.push(mark);
        }
    }
}

#[cfg(test)]
mod tests {
    use flummux_protocol::{Color, Size};

    use super::*;
    use crate::render::MESSAGE_STYLE;
    use crate::render::tests::{RED, span};
    use crate::screen::new_screen;

    #[test]
    fn marks_that_start_a_span_join_the_cell_before() {
        let spans = [span(MESSAGE_STYLE, "e"), span(RED, "\u{301}b")];
        let cells = styled_cells(&spans, 5);
        assert_eq!(cells.len(), 2);
        assert_eq!((cells[0].ch, cells[0].fg), ('e', Color::Default));
        assert_eq!(cells[0].zerowidth.as_slice(), ['\u{301}']);
        assert_eq!((cells[1].ch, cells[1].fg), ('b', Color::Indexed(1)));
        let full = styled_cells(&spans, 1);
        assert_eq!(full.len(), 1);
        assert_eq!(full[0].zerowidth.as_slice(), ['\u{301}']);
        let wide = styled_cells(&[span(MESSAGE_STYLE, "中"), span(RED, "\u{301}")], 4);
        assert_eq!(wide[0].zerowidth.as_slice(), ['\u{301}']);
        assert_eq!(wide[1].zerowidth.len(), 0);
        let many = "\u{301}".repeat(MAX_ZEROWIDTH + 3);
        let capped = styled_cells(&[span(MESSAGE_STYLE, "e"), span(RED, &many)], 4);
        assert_eq!(capped[0].zerowidth.len(), MAX_ZEROWIDTH);
        let graves = "\u{300}".repeat(10);
        let acutes = "\u{301}".repeat(10);
        let both = [
            span(MESSAGE_STYLE, &format!("e{graves}")),
            span(RED, &acutes),
        ];
        let kept: String = styled_cells(&both, 4)[0]
            .zerowidth
            .as_slice()
            .iter()
            .collect();
        assert_eq!(kept.chars().count(), MAX_ZEROWIDTH);
        assert!(format!("{graves}{acutes}").starts_with(&kept), "{kept:?}");
        let at_the_edge = styled_cells(&[span(MESSAGE_STYLE, "中"), span(RED, "\u{301}")], 2);
        assert_eq!(at_the_edge.len(), 2);
        assert_eq!(at_the_edge[0].zerowidth.as_slice(), ['\u{301}']);
    }

    #[test]
    fn marks_after_a_clipped_base_join_no_cell() {
        let mark = || span(RED, "\u{301}");
        let clipped = styled_cells(&[span(MESSAGE_STYLE, "a"), span(RED, "b"), mark()], 1);
        assert_eq!(clipped.len(), 1);
        assert_eq!(clipped[0].zerowidth.len(), 0);
        let within = styled_cells(&[span(MESSAGE_STYLE, "ab"), mark()], 1);
        assert_eq!(within[0].zerowidth.len(), 0);
        let straddling = styled_cells(&[span(MESSAGE_STYLE, "a"), span(RED, "中"), mark()], 2);
        assert!(straddling.iter().all(|cell| cell.zerowidth.is_empty()));
        let first = styled_cells(&[mark(), span(MESSAGE_STYLE, "a")], 2);
        assert_eq!(first.len(), 1);
        assert_eq!((first[0].ch, first[0].zerowidth.len()), ('a', 0));
    }

    #[test]
    fn a_line_wider_than_a_terminal_keeps_its_start() {
        let text = format!("{}e\u{301}世{}", "a".repeat(510), "b".repeat(100));
        let cells = padded_row(&text, 700);
        assert_eq!(cells.len(), 700);
        let chars: String = cells.iter().map(|c| c.ch).collect();
        assert!(chars.starts_with(&"a".repeat(510)), "{chars}");
        assert_eq!(cells[510].zerowidth.len(), 1, "the mark stays on its e");
        assert_eq!(cells[511].ch, '世');
        assert_eq!(cells[512].width, CellWidth::WideSpacer);
        assert_eq!(cells[513..613], padded_row(&"b".repeat(100), 100)[..]);
        assert!(cells[613..].iter().all(|c| *c == Cell::blank()));
        assert_eq!(padded_row(&"c".repeat(1000), 600).len(), 600);
    }

    #[test]
    fn a_message_with_combining_marks_is_not_cut_short() {
        let cells = padded_row(&"e\u{301}".repeat(5), 5);
        assert_eq!(cells.len(), 5);
        assert!(
            cells
                .iter()
                .all(|c| c.ch == 'e' && c.zerowidth.as_slice() == ['\u{301}'])
        );
    }

    #[test]
    fn a_wide_char_that_would_straddle_the_end_is_left_out() {
        let cells = padded_row("ab中", 3);
        assert_eq!(cells.iter().map(|c| c.ch).collect::<String>(), "ab ");
    }

    #[test]
    fn a_cut_wide_char_leaves_a_space_in_its_own_style() {
        let spans = [span(MESSAGE_STYLE, "a"), span(RED, "中")];
        let cells = styled_cells(&spans, 2);
        assert_eq!(cells, [MESSAGE_STYLE.cell('a'), RED.cell(' ')]);
    }

    #[test]
    fn marks_past_what_a_cell_holds_cost_no_later_character() {
        let text = format!("e{}x", "\u{301}".repeat(100_000));
        let cells = styled_cells(&[span(RED, &text)], 5);
        assert_eq!(cells.iter().map(|c| c.ch).collect::<String>(), "ex");
        assert_eq!(cells[0].zerowidth.len(), MAX_ZEROWIDTH);
    }

    #[test]
    fn a_text_takes_the_columns_it_measures() {
        let texts = [
            "",
            "abc",
            "a中b字",
            "中中中",
            "e\u{301}x\u{301}",
            "\u{301}ab",
            "\u{301}",
            "a\tb\x1b[31m",
            "a\u{200b}b\u{202e}",
            "\u{26a0}\u{fe0f}!",
            "\u{1f468}\u{200d}\u{1f469}",
        ];
        for text in texts {
            for cols in 0..=12 {
                let cells = styled_cells(&[span(RED, text)], cols);
                assert_eq!(
                    cells.len(),
                    text_width(text).min(usize::from(cols)),
                    "{text:?} {cols}"
                );
                for (at, cell) in cells.iter().enumerate() {
                    let next = cells.get(at + 1).map(|c| c.width);
                    let wide = cell.width == CellWidth::Wide;
                    assert_eq!(
                        wide,
                        next == Some(CellWidth::WideSpacer),
                        "{text:?} {cols} {at}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_row_of_text_is_what_a_pane_would_show() {
        for text in [
            "abc",
            "a中b",
            "e\u{301}x",
            "中\u{301}\u{302}b",
            "\u{26a0}\u{fe0f}!",
            "\u{1f44d}\u{1f3fd}",
            "🇫🇷🇩x",
            "✊🏽1\u{fe0f}\u{20e3}x",
            "🏽👍",
            "a\u{fe0f}b",
        ] {
            let mut pane = new_screen(Size::new(10, 1), 0);
            pane.feed(text.as_bytes());
            assert_eq!(padded_row(text, 10), pane.snapshot().cells, "{text:?}");
        }
    }

    #[test]
    fn an_emoji_of_several_characters_is_one_cluster() {
        for emoji in ["\u{26a0}\u{fe0f}", "1\u{fe0f}\u{20e3}", "👍🏽", "✊🏽", "🇫🇷"] {
            assert_eq!(text_width(emoji), 2, "{emoji:?}");
            let shown = format!("a{emoji}{emoji}b");
            let texts: Vec<&str> = clusters(&shown).map(|cluster| cluster.text).collect();
            assert_eq!(texts, ["a", emoji, emoji, "b"]);
            assert_eq!(padded_row(emoji, 1), [Cell::blank()], "{emoji:?} cut");
        }
        assert_eq!(text_width("🇫🇷🇩"), 3);
        assert_eq!(text_width("🏽👍"), 4);
    }

    #[test]
    fn a_joiner_shows_as_a_mark_and_joins_nothing() {
        let shown: String = padded_row("👨\u{200d}👩", 5).iter().map(|c| c.ch).collect();
        assert_eq!(shown, "👨 \u{FFFD}👩 ");
        assert_eq!(text_width("👨\u{200d}👩"), 5);
    }

    #[test]
    fn a_mark_after_a_hidden_character_joins_what_is_shown() {
        let cells = padded_row("\t\u{301}\u{202e}\u{301}b", 4);
        assert_eq!(
            cells.iter().map(|c| c.ch).collect::<String>(),
            " \u{FFFD}b "
        );
        let marks: Vec<_> = cells.iter().map(|c| c.zerowidth.len()).collect();
        assert_eq!(marks, [1, 1, 0, 0]);
    }

    #[test]
    fn marks_with_nothing_before_them_are_dropped() {
        assert_eq!(padded_row("\u{301}", 2), vec![Cell::blank(); 2]);
        assert_eq!(padded_row("\u{301}a", 2), padded_row("a", 2));
    }
}
