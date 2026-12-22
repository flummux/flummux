//! Floating boxes: text laid out for a client's size and drawn over its
//! composed grid.

use std::ops::Range;

use flummux_config::BoxPosition;
use flummux_protocol::{Attrs, Cell, CellWidth, Cursor, CursorStyle, Size};

use super::Grid;
use super::glyphs::{Neighbours, float_glyph};
use super::style::{BorderStyle, Look};
use super::text::{Wrap, padded_row, text_width, wrap};
use crate::floating::{Content, Screen};
use crate::layout::Rect;

/// Columns a box takes beyond its text: a frame and a blank on each side.
const SIDES: u16 = 4;
/// Columns kept clear of the client's edges: at least one blank each side
/// beyond the box's own frame and padding.
const MARGIN: u16 = 2;
/// Columns a title or footer needs beyond its text: a space on each side.
const LABEL_PADDING: usize = 2;
/// Column of the frame's top and bottom edge where a label's text starts.
const LABEL_COL: usize = 3;

/// A box laid out for one client: where it goes and its cells.
#[derive(Debug, Clone)]
pub(crate) struct Panel {
    /// The box including its frame.
    pub(crate) rect: Rect,
    /// The title's cells, without trailing blanks.
    title: Vec<Cell>,
    /// One row of exactly the text width per body line.
    body: Vec<Vec<Cell>>,
    /// The footer's cells, without trailing blanks.
    footer: Vec<Cell>,
    /// Where the cursor shows, for a box that takes a line of text: the
    /// client's row and column just after its last character.
    pub(crate) caret: Option<(u16, u16)>,
}

/// Lays `content` out on `screen` at `position`. `None` when the box cannot
/// fit there: no room for any text, more rows than there are, or, for a body
/// wrapped by width, rows that would not show every character of it (a wide
/// character in one column, or more combining marks on one character than a
/// cell holds).
pub(crate) fn lay_out(content: &Content, screen: Screen, position: BoxPosition) -> Option<Panel> {
    let avail = usize::from(screen.area(position).cols.saturating_sub(SIDES + MARGIN));
    if avail == 0 {
        return None;
    }
    let widest = content.body.split('\n').map(text_width).max().unwrap_or(0);
    let footer = content.footer.as_deref().unwrap_or("");
    let wanted = [
        widest,
        text_width(&content.title) + LABEL_PADDING,
        text_width(footer) + LABEL_PADDING,
        1,
    ]
    .into_iter()
    .max()
    .unwrap_or(1);
    let text_cols = u16::try_from(avail.min(wanted)).ok()?;
    let mut lines = wrap(&content.body, text_cols, content.wrap);
    if lines.is_empty() {
        lines.push(String::new());
    }
    let rows = u16::try_from(lines.len() + 2).ok()?;
    let cols = text_cols + SIDES;
    let rect = place(Size { cols, rows }, screen, position)?;
    let body: Vec<Vec<Cell>> = lines.iter().map(|l| padded_row(l, text_cols)).collect();
    if content.wrap == Wrap::Width && !shows_whole(&content.body, &lines, &body) {
        return None;
    }
    let label_cols = text_cols.saturating_sub(2);
    let caret = content.caret.then(|| caret_after(rect, &lines)).flatten();
    Some(Panel {
        rect,
        title: label(&content.title, label_cols),
        body,
        footer: label(footer, label_cols),
        caret,
    })
}

/// Where a box of `size`, its frame included, goes on `screen` at `position`.
/// `None` when it is larger than the area it is placed in ([`Screen::area`]).
fn place(size: Size, screen: Screen, position: BoxPosition) -> Option<Rect> {
    let area = screen.area(position);
    let spare_cols = area.cols.checked_sub(size.cols)?;
    let spare_rows = area.rows.checked_sub(size.rows)?;
    let col = match position {
        BoxPosition::TopLeft | BoxPosition::BottomLeft => 0,
        BoxPosition::Top | BoxPosition::Center | BoxPosition::Bottom => spare_cols / 2,
        BoxPosition::TopRight | BoxPosition::BottomRight => spare_cols,
    };
    let row = match position {
        BoxPosition::TopLeft | BoxPosition::Top | BoxPosition::TopRight => 0,
        BoxPosition::Center => spare_rows / 2,
        BoxPosition::BottomLeft | BoxPosition::Bottom | BoxPosition::BottomRight => spare_rows,
    };
    Some(Rect {
        col: area.col + col,
        row: area.row + row,
        cols: size.cols,
        rows: size.rows,
    })
}

/// The client's row and column just after the last of `lines`, which are
/// drawn inside `rect`.
fn caret_after(rect: Rect, lines: &[String]) -> Option<(u16, u16)> {
    let last = lines.last()?;
    let row = rect.row + 1 + u16::try_from(lines.len() - 1).ok()?;
    let col = rect.col + 2 + u16::try_from(text_width(last)).ok()?;
    Some((row, col))
}

/// The smallest screen a full-screen box is laid out on.
const MIN_FULL: Size = Size { cols: 12, rows: 3 };

/// Lays `content`'s title and footer out on a frame over the whole of a
/// client of `size`, with an empty body for [`Panel::with_body`] to fill.
/// `None` below [`MIN_FULL`].
pub(crate) fn full_panel(content: &Content, client: Size) -> Option<Panel> {
    if client.cols < MIN_FULL.cols || client.rows < MIN_FULL.rows {
        return None;
    }
    let label_cols = client.cols - SIDES - 2;
    Some(Panel {
        rect: Rect {
            col: 0,
            row: 0,
            cols: client.cols,
            rows: client.rows,
        },
        title: label(&content.title, label_cols),
        body: Vec::new(),
        footer: label(content.footer.as_deref().unwrap_or(""), label_cols),
        caret: None,
    })
}

impl Panel {
    /// This panel with `body` inside its frame, one row of cells per line,
    /// cut to [`Panel::body_size`].
    pub(crate) fn with_body(self, mut body: Vec<Vec<Cell>>) -> Panel {
        let size = self.body_size();
        body.truncate(usize::from(size.rows));
        for row in &mut body {
            row.truncate(usize::from(size.cols));
        }
        Panel { body, ..self }
    }

    /// Whether the panel fits a grid of `size`, so that
    /// [`overlay_float`] draws it.
    fn fits(&self, size: Size) -> bool {
        let rect = self.rect;
        usize::from(rect.col) + usize::from(rect.cols) <= usize::from(size.cols)
            && usize::from(rect.row) + usize::from(rect.rows) <= usize::from(size.rows)
    }

    /// The columns of `row` that [`overlay_float`] changes when it draws the
    /// panel over `grid`; `None` if it leaves the row alone.
    pub(crate) fn columns_on(&self, grid: &Grid, row: u16) -> Option<Range<u16>> {
        let rows = self.rect.row..self.rect.row.saturating_add(self.rect.rows);
        (self.fits(grid.size) && rows.contains(&row)).then(|| changed_columns(grid, self.rect, row))
    }

    /// The columns and rows inside the frame and its blanks that the body
    /// fills.
    pub(crate) fn body_size(&self) -> Size {
        Size::new(
            self.rect.cols.saturating_sub(SIDES),
            self.rect.rows.saturating_sub(2),
        )
    }
}

/// Whether `rows`, the cells laid out for `lines`, which wrapping `body`
/// gave, show every character of `body` in order, but for its line breaks.
fn shows_whole(body: &str, lines: &[String], rows: &[Vec<Cell>]) -> bool {
    let shown: String = lines
        .iter()
        .zip(rows)
        .flat_map(|(line, cells)| cells.iter().take(text_width(line)))
        .filter(|cell| cell.width != CellWidth::WideSpacer)
        .flat_map(|cell| std::iter::once(cell.ch).chain(cell.zerowidth.iter().copied()))
        .collect();
    shown.chars().eq(body.chars().filter(|&c| c != '\n'))
}

/// The cells of `text` cut to `cols` columns, without trailing blanks.
fn label(text: &str, cols: u16) -> Vec<Cell> {
    let mut cells = padded_row(text, cols);
    while cells.last().is_some_and(|c| *c == Cell::blank()) {
        cells.pop();
    }
    cells
}

/// Draws `panel` over `grid`, a grid of the client's size, and hides the
/// cursor, or for a box that takes a line of text puts the terminal's own
/// cursor after the text, and asks the host to bracket pastes, so a paste
/// cannot pass for a key while the box is up. A wide character cut by the
/// box's left or right edge is blanked, so no half is left beneath it. A
/// panel that does not fit the grid, as when the client has shrunk since it
/// was laid out, is not drawn, yet the cursor is still hidden and pastes are
/// still bracketed.
pub(crate) fn overlay_float(grid: &mut Grid, panel: &Panel, look: &Look) {
    let rect = panel.rect;
    let fits = panel.fits(grid.size);
    if fits {
        clear_beneath(grid, rect);
        draw_frame(grid, rect, look);
        draw_label(grid, rect, 0, &panel.title, look.active_border, Attrs::BOLD);
        let bottom = usize::from(rect.rows) - 1;
        draw_label(
            grid,
            rect,
            bottom,
            &panel.footer,
            look.active_border,
            Attrs::EMPTY,
        );
        draw_body(grid, rect, &panel.body);
    }
    grid.cursor.visible = false;
    if let Some((row, col)) = panel.caret.filter(|_| fits) {
        grid.cursor = Cursor {
            row,
            col,
            visible: true,
            style: CursorStyle::default(),
        };
    }
    grid.modes.bracketed_paste = true;
}

/// The index of the cell at (`row`, `col`) of `grid`.
fn index(grid: &Grid, row: usize, col: usize) -> usize {
    row * usize::from(grid.size.cols) + col
}

/// The columns of `row` that drawing a box at `rect` changes: its own, and
/// the half of a wide character its edge would leave alone, a `Wide` cell
/// just left of the box or a `WideSpacer` just right.
fn changed_columns(grid: &Grid, rect: Rect, row: u16) -> Range<u16> {
    let (left, right) = (rect.col, rect.col.saturating_add(rect.cols));
    let holds = |col: u16, width: CellWidth| {
        grid.cells[index(grid, usize::from(row), usize::from(col))].width == width
    };
    let cut_left = left > 0 && holds(left - 1, CellWidth::Wide);
    let cut_right = right < grid.size.cols && holds(right, CellWidth::WideSpacer);
    left - u16::from(cut_left)..right + u16::from(cut_right)
}

/// Blanks what is beneath the box, with the halves of wide characters its
/// edges cut.
fn clear_beneath(grid: &mut Grid, rect: Rect) {
    for row in rect.row..rect.row.saturating_add(rect.rows) {
        for col in changed_columns(grid, rect, row) {
            let i = index(grid, usize::from(row), usize::from(col));
            grid.cells[i] = Cell::blank();
        }
    }
}

/// Fills the box with blanks and draws its frame.
fn draw_frame(grid: &mut Grid, rect: Rect, look: &Look) {
    let (cols, rows) = (usize::from(rect.cols), usize::from(rect.rows));
    let on_frame = |row: usize, col: usize| {
        row < rows && col < cols && (row == 0 || row + 1 == rows || col == 0 || col + 1 == cols)
    };
    for row in 0..rows {
        for col in 0..cols {
            let near = Neighbours::NONE
                .with(Neighbours::UP, row > 0 && on_frame(row - 1, col))
                .with(Neighbours::DOWN, on_frame(row + 1, col))
                .with(Neighbours::LEFT, col > 0 && on_frame(row, col - 1))
                .with(Neighbours::RIGHT, on_frame(row, col + 1));
            let cell = if on_frame(row, col) {
                look.active_border.cell(float_glyph(look.lines, near))
            } else {
                Cell::blank()
            };
            let i = index(
                grid,
                usize::from(rect.row) + row,
                usize::from(rect.col) + col,
            );
            grid.cells[i] = cell;
        }
    }
}

/// Draws `cells` on the frame's `row`, at the label column with a space
/// either side, in `style` with `extra` attributes. Nothing for no text.
fn draw_label(
    grid: &mut Grid,
    rect: Rect,
    row: usize,
    cells: &[Cell],
    style: BorderStyle,
    extra: Attrs,
) {
    if cells.is_empty() {
        return;
    }
    let first = usize::from(rect.col) + LABEL_COL - 1;
    let styled_cell = |cell: &Cell| Cell {
        fg: style.fg,
        bg: style.bg,
        attrs: style.attrs | extra,
        ..cell.clone()
    };
    let spaced = std::iter::once(Cell::blank())
        .chain(cells.iter().cloned())
        .chain(std::iter::once(Cell::blank()));
    for (offset, cell) in spaced.enumerate() {
        let i = index(grid, usize::from(rect.row) + row, first + offset);
        grid.cells[i] = styled_cell(&cell);
    }
}

/// Copies the body's rows into the box, inside the frame and one blank.
fn draw_body(grid: &mut Grid, rect: Rect, body: &[Vec<Cell>]) {
    for (n, cells) in body.iter().enumerate() {
        let start = index(
            grid,
            usize::from(rect.row) + 1 + n,
            usize::from(rect.col) + 2,
        );
        grid.cells[start..start + cells.len()].clone_from_slice(cells);
    }
}

#[cfg(test)]
mod tests {
    use flummux_config::BorderLines;
    use flummux_protocol::{Color, CursorShape, MAX_ZEROWIDTH};

    use super::super::tests::{at, snapshot, text};
    use super::super::{View, compose};
    use super::*;

    /// A grid of `size` with `rows` of pane text, the box drawn over it.
    fn drawn(size: Size, rows: &[&str], panel: &Panel, look: &Look) -> Grid {
        let mut g = compose(size, &View::single(snapshot(size, rows)), look);
        overlay_float(&mut g, panel, look);
        g
    }

    /// `content` laid out in the centre of a client of `size` with no status
    /// bar.
    fn centred(content: &Content, size: Size) -> Option<Panel> {
        lay_out(content, size.into(), BoxPosition::Center)
    }

    /// Asserts every `Wide` cell is followed by its spacer and every spacer
    /// preceded by a `Wide`.
    fn assert_pairs_intact(g: &Grid) {
        let cols = usize::from(g.size.cols);
        for row in g.cells.chunks(cols) {
            for (col, cell) in row.iter().enumerate() {
                let next = row.get(col + 1).map(|c| c.width);
                let prev = col.checked_sub(1).map(|c| row[c].width);
                if cell.width == CellWidth::Wide {
                    assert_eq!(next, Some(CellWidth::WideSpacer), "col {col}");
                }
                if cell.width == CellWidth::WideSpacer {
                    assert_eq!(prev, Some(CellWidth::Wide), "col {col}");
                }
            }
        }
    }

    /// How many wide characters row `row` of `g` holds.
    fn wide_cells(g: &Grid, row: usize) -> usize {
        let cols = usize::from(g.size.cols);
        g.cells[row * cols..(row + 1) * cols]
            .iter()
            .filter(|c| c.width == CellWidth::Wide)
            .count()
    }

    #[test]
    fn a_full_panel_covers_the_screen_from_12_by_3() {
        let content = Content::new("choose-tree", "", Some("Enter chooses, q quits"));
        assert!(full_panel(&content, Size::new(11, 3)).is_none());
        assert!(full_panel(&content, Size::new(12, 2)).is_none());
        let panel = full_panel(&content, Size::new(12, 3)).unwrap();
        assert_eq!((panel.rect.cols, panel.rect.rows), (12, 3));
        assert_eq!(panel.body_size(), Size::new(8, 1));
        let size = Size::new(30, 5);
        let rows = vec![
            padded_row("a", 26),
            padded_row("b", 26),
            padded_row("c", 26),
            padded_row("d", 26),
        ];
        let panel = full_panel(&content, size).unwrap().with_body(rows);
        let g = drawn(size, &[], &panel, &Look::default());
        assert_eq!(text(&g, 0), "╭─ choose-tree ──────────────╮");
        assert_eq!(text(&g, 1), "│ a                          │");
        assert_eq!(text(&g, 3), "│ c                          │");
        assert_eq!(text(&g, 4), "╰─ Enter chooses, q quits ───╯");
    }

    #[test]
    fn a_box_is_centred_with_its_title_body_and_footer() {
        let content = Content::new("Note", "hello world", Some("any key"));
        let size = Size::new(20, 6);
        let panel = centred(&content, size).unwrap();
        assert_eq!(
            (
                panel.rect.col,
                panel.rect.row,
                panel.rect.cols,
                panel.rect.rows
            ),
            (2, 1, 15, 3)
        );
        let g = drawn(size, &[], &panel, &Look::default());
        assert_eq!(text(&g, 0), " ".repeat(20));
        assert_eq!(text(&g, 1), "  ╭─ Note ──────╮   ");
        assert_eq!(text(&g, 2), "  │ hello world │   ");
        assert_eq!(text(&g, 3), "  ╰─ any key ───╯   ");
        assert_eq!(at(&g, 1, 2).fg, Color::Indexed(2));
        assert!(at(&g, 1, 5).attrs.contains(Attrs::BOLD));
        assert_eq!(at(&g, 2, 4).fg, Color::Default);
        assert_eq!(at(&g, 3, 5).ch, 'a');
        assert_eq!(at(&g, 3, 5).fg, Color::Indexed(2));
        assert!(!at(&g, 3, 5).attrs.contains(Attrs::BOLD));
    }

    /// An 80x24 terminal whose status bar leaves `rows` rows from `row` on.
    fn terminal(row: u16, rows: u16) -> Screen {
        Screen {
            size: Size::new(80, 24),
            window: Rect {
                col: 0,
                row,
                cols: 80,
                rows,
            },
        }
    }

    #[test]
    fn a_box_goes_where_its_position_says_clear_of_the_bar() {
        let content = Content::new("", "abcdef", None);
        let bars = [
            ("top", terminal(1, 23), 1, 21),
            ("bottom", terminal(0, 23), 0, 20),
            ("off", terminal(0, 24), 0, 21),
        ];
        for (bar, screen, top, bottom) in bars {
            let places = [
                (BoxPosition::TopLeft, 0, top),
                (BoxPosition::Top, 35, top),
                (BoxPosition::TopRight, 70, top),
                (BoxPosition::Center, 35, 10),
                (BoxPosition::BottomLeft, 0, bottom),
                (BoxPosition::Bottom, 35, bottom),
                (BoxPosition::BottomRight, 70, bottom),
            ];
            for (position, col, row) in places {
                let panel = lay_out(&content, screen, position).expect("a small box fits");
                let expected = Rect {
                    col,
                    row,
                    cols: 10,
                    rows: 3,
                };
                assert_eq!(panel.rect, expected, "{position:?}, bar {bar}");
            }
        }
    }

    #[test]
    fn only_a_centred_box_may_take_the_bar_s_row() {
        let lines = |n: usize| Content::new("", &vec!["x"; n].join("\n"), None);
        let screen = terminal(1, 23);
        assert!(lay_out(&lines(21), screen, BoxPosition::Top).is_some());
        assert!(lay_out(&lines(22), screen, BoxPosition::Top).is_none());
        assert!(lay_out(&lines(22), screen, BoxPosition::Center).is_some());
        assert!(lay_out(&lines(23), screen, BoxPosition::Center).is_none());
    }

    #[test]
    fn a_caret_box_shows_the_cursor_after_its_text() {
        let size = Size::new(80, 24);
        let content = Content::new(
            "Rename window",
            "vim",
            Some("Enter renames, Escape cancels"),
        )
        .wrapped_by_width()
        .with_caret();
        let panel = centred(&content, size).unwrap();
        let g = drawn(size, &[], &panel, &Look::default());
        assert!(g.cursor.visible);
        assert_eq!(
            (g.cursor.row, g.cursor.col),
            (panel.rect.row + 1, panel.rect.col + 2 + 3)
        );
        let empty = centred(&content.with_body(""), size).unwrap();
        assert_eq!(empty.caret, Some((empty.rect.row + 1, empty.rect.col + 2)));
        let plain = centred(&Content::new("", "hi", None), Size::new(10, 3)).unwrap();
        assert_eq!(plain.caret, None);
        let g = drawn(Size::new(10, 3), &[], &plain, &Look::default());
        assert!(!g.cursor.visible);
    }

    #[test]
    fn a_caret_box_shows_the_terminals_own_cursor() {
        let size = Size::new(80, 24);
        let content = Content::new("Rename window", "vim", None).with_caret();
        let panel = lay_out(&content, size.into(), BoxPosition::Center).unwrap();
        let mut pane = snapshot(size, &[]);
        pane.cursor.style = CursorStyle::Shaped {
            shape: CursorShape::Bar,
            blinking: false,
        };
        let mut g = compose(size, &View::single(pane), &Look::default());
        overlay_float(&mut g, &panel, &Look::default());
        assert!(g.cursor.visible);
        assert_eq!(g.cursor.style, CursorStyle::default());
    }

    #[test]
    fn the_caret_follows_the_last_wrapped_line_and_hides_with_the_box() {
        let size = Size::new(20, 8);
        let content = Content::new("T", &"x".repeat(20), None)
            .wrapped_by_width()
            .with_caret();
        let panel = centred(&content, size).unwrap();
        assert_eq!(panel.rect.cols, 14 + SIDES);
        assert_eq!(
            panel.caret,
            Some((panel.rect.row + 2, panel.rect.col + 2 + 6)),
            "twenty characters in fourteen columns end six into the second line"
        );
        let mut g = compose(size, &View::single(snapshot(size, &[])), &Look::default());
        let smaller = Size::new(4, 4);
        let mut small = compose(
            smaller,
            &View::single(snapshot(smaller, &[])),
            &Look::default(),
        );
        overlay_float(&mut small, &panel, &Look::default());
        assert!(
            !small.cursor.visible,
            "a box that does not fit shows no cursor"
        );
        overlay_float(&mut g, &panel, &Look::default());
        assert!(g.cursor.visible);
    }

    #[test]
    fn boxes_fit_or_refuse_at_every_size() {
        let long = Content::new("Message", &"word ".repeat(40), None);
        assert!(centred(&long, Size::new(80, 24)).is_some());
        assert!(centred(&long, Size::new(20, 5)).is_none());
        let short = Content::new("", "hi", None);
        assert_eq!(
            centred(&short, Size::new(8, 3)).map(|p| p.rect.cols),
            Some(6)
        );
        assert!(centred(&short, Size::new(6, 10)).is_none());
        assert!(centred(&short, Size::new(80, 2)).is_none());
        assert!(centred(&short, Size { cols: 0, rows: 0 }).is_none());
        for cols in 0..=12 {
            for rows in 0..=5 {
                let size = Size { cols, rows };
                if let Some(panel) = centred(&long, size) {
                    let g = drawn(size, &[], &panel, &Look::default());
                    assert_eq!(g.cells.len(), size.area());
                }
            }
        }
    }

    #[test]
    fn wide_characters_keep_their_spacer_inside_and_at_the_edges() {
        let content = Content::new("世界", "世界世界世界", Some("世"));
        for cols in 20..=24 {
            let size = Size::new(cols, 5);
            let panel = centred(&content, size).unwrap();
            let mut g = compose(size, &View::single(snapshot(size, &[])), &Look::default());
            for row in 0..usize::from(size.rows) {
                for col in (0..usize::from(cols) - 1).step_by(2) {
                    let i = row * usize::from(cols) + col;
                    g.cells[i].ch = '世';
                    g.cells[i].width = CellWidth::Wide;
                    g.cells[i + 1].width = CellWidth::WideSpacer;
                }
            }
            assert_pairs_intact(&g);
            overlay_float(&mut g, &panel, &Look::default());
            assert_pairs_intact(&g);
        }
    }

    #[test]
    fn a_title_or_footer_cut_through_a_wide_character_leaves_no_half() {
        let content = Content::new("世世世", "hi", Some("世世世"));
        let size = Size::new(13, 4);
        let panel = centred(&content, size).unwrap();
        assert_eq!(panel.rect.cols, 11);
        let g = drawn(size, &[], &panel, &Look::default());
        assert_pairs_intact(&g);
        let wide = |row| wide_cells(&g, row);
        assert_eq!((wide(0), wide(2)), (2, 2), "the third character is cut");
    }

    #[test]
    fn a_wide_body_wrapped_at_a_row_boundary_keeps_each_pair_whole() {
        let content = Content::new("", "世世世世", None);
        let size = Size::new(11, 6);
        let panel = centred(&content, size).unwrap();
        assert_eq!(panel.rect.rows, 4);
        let g = drawn(size, &[], &panel, &Look::default());
        assert_pairs_intact(&g);
        for row in [2, 3] {
            assert_eq!(wide_cells(&g, row), 2, "row {row}");
        }
    }

    /// The text a panel's body rows show, row by row joined, without the
    /// blanks that pad each row.
    fn body_shown(panel: &Panel) -> String {
        panel
            .body
            .iter()
            .map(|row| {
                let text: String = row
                    .iter()
                    .filter(|c| c.width != CellWidth::WideSpacer)
                    .flat_map(|c| std::iter::once(c.ch).chain(c.zerowidth.iter().copied()))
                    .collect();
                text.trim_end().to_owned()
            })
            .collect()
    }

    #[test]
    fn a_body_wrapped_by_width_is_not_laid_out_where_it_would_lose_a_character() {
        let path = Content::new("", "/\u{4e2d}.toml", None).wrapped_by_width();
        assert!(centred(&path, Size::new(7, 256)).is_none(), "one column");
        let fits = centred(&path, Size::new(8, 256)).expect("two columns");
        assert_eq!(body_shown(&fits), "/\u{4e2d}.toml");
        let marks = format!("a{};id^M", "\u{301}".repeat(600));
        let piled = Content::new("", &marks, None).wrapped_by_width();
        for cols in [12, 80, u16::MAX] {
            assert!(centred(&piled, Size::new(cols, 256)).is_none(), "{cols}");
        }
        let prose = Content::new("", "/\u{4e2d}.toml", None);
        assert!(
            centred(&prose, Size::new(7, 256)).is_some(),
            "prose may mark it"
        );
    }

    #[test]
    fn combining_marks_a_cell_holds_are_drawn_with_the_rest_of_the_line() {
        let marked = format!("a{};id^M", "\u{301}".repeat(MAX_ZEROWIDTH));
        let content = Content::new("", &marked, None).wrapped_by_width();
        for cols in [8, 12, 80] {
            let panel = centred(&content, Size::new(cols, 24)).expect("fits");
            assert_eq!(body_shown(&panel), marked, "{cols}");
            let g = drawn(Size::new(cols, 24), &[], &panel, &Look::default());
            let rows: String = (0..24).map(|row| text(&g, row)).collect();
            assert!(rows.contains('M'), "{cols}: {rows}");
        }
    }

    #[test]
    fn simple_lines_draw_an_ascii_box() {
        let look = Look {
            lines: BorderLines::Simple,
            ..Look::default()
        };
        let panel = centred(&Content::new("", "hi", None), Size::new(10, 3)).unwrap();
        let g = drawn(Size::new(10, 3), &[], &panel, &look);
        assert_eq!(text(&g, 0).trim(), "+----+");
        assert_eq!(text(&g, 1).trim(), "| hi |");
    }

    #[test]
    fn a_box_hides_the_cursor_and_asks_for_bracketed_paste() {
        let panel = centred(&Content::new("", "hi", None), Size::new(10, 3)).unwrap();
        let g = drawn(Size::new(10, 3), &[], &panel, &Look::default());
        assert!(!g.cursor.visible);
        assert!(g.modes.bracketed_paste);
    }
}
