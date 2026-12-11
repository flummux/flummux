//! The status bar's row: a session's expanded status line laid out at one
//! client's width, and the client's frame built around it.

use std::iter::repeat;
use std::ops::Range;

use flummux_config::StatusPosition;
use flummux_protocol::{Cell, Size};

use super::{BorderStyle, Grid, styled_cells};
use crate::format::Span;
use crate::screen::text_width;

mod list;

/// A session's status bar, expanded: each part as runs of styled text, for
/// every client to lay out at its own width.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct StatusLine {
    /// `status-left`.
    pub(crate) left: Vec<Span>,
    /// `status-right`.
    pub(crate) right: Vec<Span>,
    /// One entry per window of the session, by index.
    pub(crate) windows: Vec<Vec<Span>>,
    /// Which of `windows` is the session's current window.
    pub(crate) current: Option<usize>,
    /// What goes between two entries of `windows`.
    pub(crate) separator: Vec<Span>,
}

/// A status line and how to lay it out.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Bar<'a> {
    /// What the bar shows.
    pub(crate) line: &'a StatusLine,
    /// The style of the cells the parts leave, and of the list's markers.
    pub(crate) style: BorderStyle,
    /// The most cells the left takes.
    pub(crate) left_length: u16,
    /// The most cells the right takes.
    pub(crate) right_length: u16,
    /// The row of the terminal the bar takes.
    pub(crate) position: StatusPosition,
}

/// The bar's row laid out at one client's width.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StatusRow {
    /// Exactly the row's width of cells.
    pub(crate) cells: Vec<Cell>,
    /// For each of the line's `windows`, by index, the columns of the row
    /// its entry shows in: empty when it is not shown.
    pub(crate) entries: Vec<Range<u16>>,
}

/// The bar's row at `cols` columns, exactly `cols` cells: the left cut to
/// its length, the window list after it, and the right cut to its length
/// in the columns the left leaves, ending at the last column. The left
/// takes its columns first, then the right, and the list what is between.
/// Every cell they leave is a space in the bar's style. The row also says
/// the columns each window's entry shows in.
pub(crate) fn status_row(bar: &Bar<'_>, cols: u16) -> StatusRow {
    let line = bar.line;
    let mut row = styled_cells(&line.left, bar.left_length.min(cols));
    let rest = cols - width(&row);
    let right = styled_cells(&line.right, bar.right_length.min(rest));
    let list_cols = rest - width(&right);
    let reach = usize::from(list_cols) + 2;
    let before_current = |index: usize| line.current.is_some_and(|current| index < current);
    let entries: Vec<Vec<Cell>> = line
        .windows
        .iter()
        .enumerate()
        .map(|(index, entry)| reachable_cells(entry, reach, before_current(index)))
        .collect();
    let before = reachable_cells(&line.separator, reach, true);
    let after = reachable_cells(&line.separator, reach, false);
    let list_start = width(&row);
    let list = list::list_cells(
        &entries,
        list::Separators {
            before: &before,
            after: &after,
        },
        line.current,
        list_cols,
        bar.style,
    );
    row.extend(list.cells);
    let entries = list
        .entries
        .into_iter()
        .map(|cols| cols.start + list_start..cols.end + list_start)
        .collect();
    let blank = Cell {
        fg: bar.style.fg,
        bg: bar.style.bg,
        attrs: bar.style.attrs,
        ..Cell::blank()
    };
    row.resize(usize::from(cols) - right.len(), blank);
    row.extend(right);
    StatusRow {
        cells: row,
        entries,
    }
}

/// The cells of a part of the window list that the list, `reach - 2`
/// columns wide, can show: its first `reach` cells, or its last when it is
/// `before_current`, as the list only ever shows the end of what is left
/// of the current window. The two cells past the list's width keep the
/// list's `<` and `>` markers where the whole part would put them.
fn reachable_cells(spans: &[Span], reach: usize, before_current: bool) -> Vec<Cell> {
    let reach16 = u16::try_from(reach).unwrap_or(u16::MAX);
    if !before_current {
        return styled_cells(spans, reach16);
    }
    let end = spans_end(spans, reach);
    let wide: usize = end.iter().map(|span| text_width(&span.text)).sum();
    styled_cells(&end, u16::try_from(wide).unwrap_or(reach16))
}

/// The end of `spans` that is at most `cells` wide: their last `cells`
/// cells, or a cell less where a wide character crosses the cut. A
/// character left out takes its combining marks with it.
fn spans_end(spans: &[Span], cells: usize) -> Vec<Span> {
    let mut left = cells;
    let mut kept = Vec::new();
    for span in spans.iter().rev() {
        let wide = text_width(&span.text);
        if wide <= left {
            kept.push(span.clone());
            left -= wide;
            continue;
        }
        let excess = wide - left;
        let mut skipped = 0;
        let start = span
            .text
            .char_indices()
            .find(|&(_, c)| {
                let width = text_width(c.encode_utf8(&mut [0; 4]));
                if skipped >= excess && width > 0 {
                    return true;
                }
                skipped += width;
                false
            })
            .map_or(span.text.len(), |(at, _)| at);
        if start < span.text.len() {
            kept.push(Span {
                style: span.style,
                text: span.text[start..].to_owned(),
            });
        }
        break;
    }
    kept.reverse();
    kept
}

/// The columns `cells` take, which are never more than a row's.
fn width(cells: &[Cell]) -> u16 {
    u16::try_from(cells.len()).unwrap_or(u16::MAX)
}

/// The part of a client's terminal of `client` that its window takes: all
/// of it, or one row less when the bar is at `position` and the terminal
/// has at least two rows.
pub(crate) fn window_area(client: Size, position: Option<StatusPosition>) -> Size {
    match bar_row(client, position) {
        Some(_) => Size::new(client.cols, client.rows - 1),
        None => client,
    }
}

/// The row of a terminal of `client` the bar takes at `position`; `None`
/// when the bar is off or the terminal has fewer than two rows.
pub(crate) fn bar_row(client: Size, position: Option<StatusPosition>) -> Option<u16> {
    match position? {
        _ if client.rows < 2 => None,
        StatusPosition::Top => Some(0),
        StatusPosition::Bottom => Some(client.rows - 1),
    }
}

/// A frame of `client`'s size with `cells` on `row` and `window`, a grid of
/// the rest ([`window_area`]), on the other rows, its cursor moved with it.
pub(crate) fn frame_with_status(window: Grid, client: Size, row: u16, cells: &[Cell]) -> Grid {
    let cols = usize::from(client.cols);
    let window_cols = usize::from(window.size.cols);
    let mut source = window.cells.into_iter();
    let mut frame = Vec::with_capacity(client.area());
    for r in 0..client.rows {
        if r == row {
            frame.extend(
                cells
                    .iter()
                    .cloned()
                    .chain(repeat(Cell::blank()))
                    .take(cols),
            );
        } else {
            let line = source.by_ref().take(window_cols);
            frame.extend(line.chain(repeat(Cell::blank())).take(cols));
        }
    }
    let mut cursor = window.cursor;
    cursor.row += u16::from(row == 0);
    Grid {
        size: client,
        cells: frame,
        cursor,
        modes: window.modes,
    }
}

#[cfg(test)]
mod tests {
    use flummux_protocol::{Attrs, Color, Cursor};

    use super::*;
    use crate::render::overlay_message_at;
    use crate::render::tests::{at, snapshot, text};
    use crate::screen::line_cells;

    const STYLE: BorderStyle = BorderStyle {
        fg: Color::Indexed(0),
        bg: Color::Indexed(2),
        attrs: Attrs::EMPTY,
    };

    fn span(text: &str, style: BorderStyle) -> Span {
        Span {
            style,
            text: text.to_owned(),
        }
    }

    fn spans(text: &str) -> Vec<Span> {
        vec![span(text, STYLE)]
    }

    fn line(left: &str, right: &str) -> StatusLine {
        StatusLine {
            left: spans(left),
            right: spans(right),
            ..StatusLine::default()
        }
    }

    fn bar(line: &StatusLine, left_length: u16, right_length: u16) -> Bar<'_> {
        Bar {
            line,
            style: STYLE,
            left_length,
            right_length,
            position: StatusPosition::Bottom,
        }
    }

    fn chars(cells: &[Cell]) -> String {
        cells.iter().map(|c| c.ch).collect()
    }

    #[test]
    fn left_and_right_are_cut_to_their_lengths() {
        let line = line("[work] xyz", "12:00");
        let cells = status_row(&bar(&line, 4, 3), 20).cells;
        assert_eq!(cells.len(), 20);
        assert_eq!(chars(&cells), "[wor             12:");
    }

    #[test]
    fn the_right_side_ends_at_the_last_column() {
        let line = line("", "ab");
        let cells = status_row(&bar(&line, 10, 40), 12).cells;
        assert_eq!(chars(&cells), "          ab");
    }

    #[test]
    fn unused_cells_are_spaces_in_the_bar_style() {
        let line = StatusLine {
            left: vec![span("x", BorderStyle::PLAIN)],
            ..StatusLine::default()
        };
        let cells = status_row(&bar(&line, 10, 40), 5).cells;
        assert_eq!(cells[0].bg, Color::Default);
        for cell in &cells[1..] {
            assert_eq!((cell.ch, cell.fg, cell.bg), (' ', STYLE.fg, STYLE.bg));
        }
    }

    #[test]
    fn the_list_follows_the_left_with_separators_between() {
        let line = StatusLine {
            left: spans("[a] "),
            windows: vec![spans("0:sh*"), spans("1:vi-")],
            current: Some(0),
            separator: spans(" "),
            ..StatusLine::default()
        };
        let cells = status_row(&bar(&line, 10, 40), 20).cells;
        assert_eq!(chars(&cells), "[a] 0:sh* 1:vi-     ");
    }

    #[test]
    fn each_entry_is_placed_after_the_left() {
        let line = StatusLine {
            left: spans("[a] "),
            windows: vec![spans("0:sh*"), spans("1:vi-")],
            current: Some(0),
            separator: spans(" "),
            ..StatusLine::default()
        };
        let row = status_row(&bar(&line, 10, 40), 20);
        assert_eq!(row.entries, [4..9, 10..15]);
    }

    #[test]
    fn a_long_list_is_fitted_between_the_sides() {
        let line = StatusLine {
            left: spans("[a] "),
            right: spans("R"),
            windows: (0..10).map(|n| spans(&format!("{n}:w "))).collect(),
            current: Some(9),
            ..StatusLine::default()
        };
        let row = status_row(&bar(&line, 10, 40), 15);
        assert_eq!(chars(&row.cells), "[a] < 8:w 9:w R");
        assert_eq!(row.entries[7..], [5..6, 6..10, 10..14]);
        assert!(row.entries[..7].iter().all(Range::is_empty));
    }

    #[test]
    fn an_entry_wider_than_a_terminal_shows_its_own_start_or_end() {
        let long = format!("[{}]", "x".repeat(598));
        let first = StatusLine {
            windows: vec![spans(&long), spans("1:b")],
            current: Some(0),
            ..StatusLine::default()
        };
        let cells = status_row(&bar(&first, 0, 0), 10).cells;
        assert_eq!(chars(&cells), "[xxxxxxxx>");
        let last = StatusLine {
            current: Some(1),
            ..first.clone()
        };
        let cells = status_row(&bar(&last, 0, 0), 10).cells;
        assert_eq!(chars(&cells), "<xxxxx]1:b");
    }

    #[test]
    fn only_the_cells_a_list_can_show_are_made() {
        let long = spans(&"x".repeat(60_000));
        assert_eq!(reachable_cells(&long, 12, false).len(), 12);
        assert_eq!(reachable_cells(&long, 12, true).len(), 12);
        let line = StatusLine {
            windows: vec![spans("0:a"), spans("1:b"), spans("2:c")],
            current: Some(1),
            separator: spans(&format!("({})", "-".repeat(60_000))),
            ..StatusLine::default()
        };
        let cells = status_row(&bar(&line, 0, 0), 10).cells;
        assert_eq!(chars(&cells), "<-----)1:>");
    }

    #[test]
    fn the_end_of_spans_drops_what_a_cut_splits() {
        let parts = [span("ae\u{301}", STYLE), span("世b", BorderStyle::PLAIN)];
        let texts = |cells| -> Vec<String> {
            spans_end(&parts, cells)
                .into_iter()
                .map(|s| s.text)
                .collect()
        };
        assert_eq!(texts(1), ["b"]);
        assert_eq!(texts(2), ["b"], "the wide character crosses the cut");
        assert_eq!(texts(3), ["世b"]);
        assert_eq!(texts(4), ["e\u{301}", "世b"]);
        assert_eq!(texts(9), ["ae\u{301}", "世b"]);
        assert_eq!(spans_end(&parts, 1)[0].style, BorderStyle::PLAIN);
        assert_eq!(spans_end(&spans("ae\u{301}b"), 1)[0].text, "b");
    }

    #[test]
    fn left_has_priority_over_right() {
        let line = line("abcdefghijklmno", "0123456789");
        let cells = status_row(&bar(&line, 20, 40), 20).cells;
        assert_eq!(chars(&cells), "abcdefghijklmno01234");
    }

    #[test]
    fn window_area_keeps_a_one_row_terminal_whole() {
        let bottom = Some(StatusPosition::Bottom);
        assert_eq!(window_area(Size::new(80, 1), bottom), Size::new(80, 1));
        assert_eq!(bar_row(Size::new(80, 1), bottom), None);
        assert_eq!(window_area(Size::new(80, 0), bottom), Size::new(80, 0));
        assert_eq!(bar_row(Size::new(80, 0), bottom), None);
        assert_eq!(window_area(Size::new(80, 24), None), Size::new(80, 24));
        assert_eq!(bar_row(Size::new(80, 24), None), None);
    }

    #[test]
    fn a_bar_takes_one_row() {
        let size = Size::new(80, 24);
        let top = Some(StatusPosition::Top);
        let bottom = Some(StatusPosition::Bottom);
        assert_eq!(window_area(size, top), Size::new(80, 23));
        assert_eq!(window_area(size, bottom), Size::new(80, 23));
        assert_eq!(bar_row(size, top), Some(0));
        assert_eq!(bar_row(size, bottom), Some(23));
    }

    fn window() -> Grid {
        let mut window = snapshot(Size::new(4, 2), &["ab", "cd"]);
        window.cursor = Cursor {
            row: 1,
            col: 1,
            visible: true,
        };
        window
    }

    #[test]
    fn a_top_bar_moves_the_window_and_its_cursor_down() {
        let frame = frame_with_status(window(), Size::new(4, 3), 0, &line_cells("BAR", 4));
        assert_eq!(frame.size, Size::new(4, 3));
        assert_eq!(text(&frame, 0), "BAR ");
        assert_eq!(text(&frame, 1), "ab  ");
        assert_eq!(text(&frame, 2), "cd  ");
        assert_eq!((frame.cursor.row, frame.cursor.col), (2, 1));
    }

    #[test]
    fn a_bottom_bar_is_the_last_row() {
        let frame = frame_with_status(window(), Size::new(4, 3), 2, &line_cells("BAR", 4));
        assert_eq!(text(&frame, 0), "ab  ");
        assert_eq!(text(&frame, 1), "cd  ");
        assert_eq!(text(&frame, 2), "BAR ");
        assert_eq!(at(&frame, 2, 0).ch, 'B');
        assert_eq!((frame.cursor.row, frame.cursor.col), (1, 1));
    }

    #[test]
    fn a_message_can_take_the_first_row() {
        let mut frame = snapshot(Size::new(4, 2), &["ab", "cd"]);
        let size = frame.size;
        overlay_message_at(&mut frame.cells, size, 0, &line_cells("hi", 4)[..2]);
        assert_eq!(text(&frame, 0), "hi  ");
        assert_eq!(at(&frame, 0, 3).attrs, Attrs::REVERSE);
        assert_eq!(text(&frame, 1), "cd  ");
    }
}
