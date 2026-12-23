//! Floating boxes: text laid out for a client's size and drawn over its
//! composed grid.

use std::ops::Range;

use flummux_config::BoxPosition;
use flummux_protocol::{Attrs, Cell, CellWidth, Cursor, CursorStyle, Size};

use super::Grid;
use super::glyphs::{Neighbours, float_glyph};
use super::message::{joined_text, spans_of, styled_chars, wrap_spans};
use super::style::{BorderStyle, Look};
use super::text::{Wrap, padded_row, text_width, wrap};
use crate::floating::{Content, Screen, Scroll};
use crate::format::Span;
use crate::layout::Rect;

/// Columns a box takes beyond its text: a frame and a blank on each side.
const SIDES: u16 = 4;
/// Columns a box leaves free of the width of the area it is placed in. Only
/// a centred box has a blank on both sides of it.
const MARGIN: u16 = 2;
/// Columns a title or footer needs beyond its text: a space on each side.
pub(super) const LABEL_PADDING: usize = 2;
/// Column of the frame's top and bottom edge where a label's text starts.
const LABEL_COL: usize = 3;
/// The columns a message's box may take, its frame included, on a client
/// too narrow for half its width to be as many.
const MIN_NOTICE_COLS: u16 = 24;
/// The smallest area a box that scrolls is laid out in, its frame included.
const MIN_SCROLL: Size = Size { cols: 24, rows: 5 };
/// What the footer of a box starts with while not all its lines are in sight.
const SCROLL_FOOTER: &str = "PgUp/PgDn scroll";

/// A box laid out for one client: where it goes and its cells.
#[derive(Debug, Clone)]
pub(crate) struct Panel {
    /// The box including its frame.
    pub(crate) rect: Rect,
    /// The title's cells, without trailing blanks.
    title: Vec<Cell>,
    /// One row per body line, none wider than the text width.
    body: Vec<Vec<Cell>>,
    /// The body lines of each row that can be highlighted, for a question.
    row_lines: Vec<Range<usize>>,
    /// The body line on the first row inside the frame.
    top: usize,
    /// The footer's cells, without trailing blanks.
    footer: Vec<Cell>,
    /// Where the cursor shows, for a box that takes a line of text: the
    /// body line and the column of it just after its last character.
    caret: Option<(usize, u16)>,
}

/// Lays `content` out on `screen` at `position`. `None` when the box cannot
/// fit there: no room for any text, more rows than there are, or, for a body
/// wrapped by width, rows that would not show every character of it (a wide
/// character in one column, or more combining marks on one character than a
/// cell holds).
pub(crate) fn lay_out(content: &Content, screen: Screen, position: BoxPosition) -> Option<Panel> {
    lay_out_in(frame, content, screen, position)
}

/// Lays `content` out as [`lay_out`] does, but with more lines than there is
/// room for in a box as tall as `position` allows, which shows its first ones
/// until [`Panel::scroll_to`] moves them. `None` below [`MIN_SCROLL`].
pub(crate) fn lay_out_scrolling(
    content: &Content,
    screen: Screen,
    position: BoxPosition,
) -> Option<Panel> {
    lay_out_in(scrolling_frame, content, screen, position)
}

/// Makes the box around so many rows of so many columns, as [`frame`] and
/// [`scrolling_frame`] do.
type Framing = fn(&Content, u16, usize, Screen, BoxPosition) -> Option<Panel>;

/// Lays `content` out on `screen` at `position` in the box `framing` makes.
fn lay_out_in(
    framing: Framing,
    content: &Content,
    screen: Screen,
    position: BoxPosition,
) -> Option<Panel> {
    let widest = widest_line(content);
    lay_out_to_footer(content, widest, screen, position, |cols| {
        lay_out_at(framing, content, cols, screen, position)
    })
}

/// Lays `content` out as [`lay_out_in`] does, with `cols` columns of text.
fn lay_out_at(
    framing: Framing,
    content: &Content,
    cols: u16,
    screen: Screen,
    position: BoxPosition,
) -> Option<Panel> {
    let mut lines = wrap(&content.body, cols, content.wrap);
    if lines.is_empty() {
        lines.push(String::new());
    }
    let framed = framing(content, cols, lines.len(), screen, position)?;
    let body: Vec<Vec<Cell>> = lines.iter().map(|l| padded_row(l, cols)).collect();
    if content.wrap == Wrap::Width && !shows_whole(&content.body, &lines, &body) {
        return None;
    }
    let caret = content.caret.then(|| caret_after(&lines)).flatten();
    Some(Panel {
        body,
        caret,
        ..framed
    })
}

/// What the edges of a message's box say.
#[derive(Debug, Clone, Copy)]
pub(crate) struct NoticeLabels<'a> {
    /// The title on its top edge, cut where the box is too narrow for it.
    pub(crate) title: &'a str,
    /// How many columns of `title` must be left for the box to fit.
    pub(crate) title_needs: usize,
    /// The text on its bottom edge, if any.
    pub(crate) footer: Option<&'a str>,
}

/// Lays a message out on `screen` at `position`, in a box with `labels` on
/// its edges, its text in the styles of `spans`. The text may be untrusted:
/// it is marked and bounded as one, as [`Content::new`] does. The box takes at
/// most half the client's width, or [`MIN_NOTICE_COLS`] if that is more, but
/// as much as any box may when it would otherwise be too tall. `None` when it
/// does not fit even then.
pub(crate) fn lay_out_notice(
    spans: &[Span],
    labels: NoticeLabels<'_>,
    screen: Screen,
    position: BoxPosition,
) -> Option<Panel> {
    let content = Content::new(labels.title, &joined_text(spans), labels.footer);
    let styles = styled_chars(spans).map(|(_, style)| style);
    let safe_spans = spans_of(content.body.chars().zip(styles));
    let widest = widest_box(screen, position);
    let usual = widest.min(MIN_NOTICE_COLS.max(screen.size.cols / 2));
    [usual, widest].into_iter().find_map(|box_cols| {
        let cols = text_cols(&content, widest_line(&content), box_cols)?;
        let body = wrap_spans(&safe_spans, cols);
        let framed = frame(&content, cols, body.len(), screen, position)?;
        let says_enough = framed.title.len() >= labels.title_needs;
        says_enough.then_some(Panel { body, ..framed })
    })
}

/// What `lay` makes of the columns of text that `content`'s labels and its
/// `widest` line need or, when that scrolls, of those that its longer footer
/// then needs too, in which its lines may even fit.
fn lay_out_to_footer(
    content: &Content,
    widest: usize,
    screen: Screen,
    position: BoxPosition,
    lay: impl Fn(u16) -> Option<Panel>,
) -> Option<Panel> {
    let box_cols = widest_box(screen, position);
    let panel = lay(text_cols(content, widest, box_cols)?)?;
    if panel.lines() <= usize::from(panel.body_size().rows) {
        return Some(panel);
    }
    lay(text_cols(&scrolling(content), widest, box_cols)?)
}

/// `content` with the footer of a box that scrolls.
fn scrolling(content: &Content) -> Content {
    let footer = match &content.footer {
        Some(footer) => format!("{SCROLL_FOOTER}, {footer}"),
        None => SCROLL_FOOTER.to_owned(),
    };
    Content {
        footer: Some(footer),
        ..content.clone()
    }
}

/// The most columns a box may take at `position`, its frame included.
pub(super) fn widest_box(screen: Screen, position: BoxPosition) -> u16 {
    screen.area(position).cols.saturating_sub(MARGIN)
}

/// The columns the widest line of `content`'s body takes.
fn widest_line(content: &Content) -> usize {
    content.body.split('\n').map(text_width).max().unwrap_or(0)
}

/// The columns of text inside a box of at most `box_cols` columns: as many
/// as its `widest` line and `content`'s labels need, if there are that many.
/// `None` when the box has no room for any text.
pub(super) fn text_cols(content: &Content, widest: usize, box_cols: u16) -> Option<u16> {
    let avail = usize::from(box_cols.checked_sub(SIDES).filter(|&cols| cols > 0)?);
    let footer = content.footer.as_deref().unwrap_or("");
    let wanted = widest
        .max(text_width(&content.title) + LABEL_PADDING)
        .max(text_width(footer) + LABEL_PADDING);
    u16::try_from(avail.min(wanted)).ok()
}

/// The box around `lines` rows of `text_cols` columns, with `content`'s
/// title and footer on its edges, placed on `screen` at `position`; its body
/// is empty. `None` when it does not fit there.
pub(super) fn frame(
    content: &Content,
    text_cols: u16,
    lines: usize,
    screen: Screen,
    position: BoxPosition,
) -> Option<Panel> {
    let size = Size {
        cols: text_cols + SIDES,
        rows: u16::try_from(lines + 2).ok()?,
    };
    Some(empty_panel(content, place(size, screen, position)?))
}

/// The box at `rect` with `content`'s title and footer on its edges, cut to
/// its width, and an empty body.
fn empty_panel(content: &Content, rect: Rect) -> Panel {
    let label_cols = rect.cols.saturating_sub(SIDES + 2);
    Panel {
        rect,
        title: label(&content.title, label_cols),
        body: Vec::new(),
        row_lines: Vec::new(),
        top: 0,
        footer: label(content.footer.as_deref().unwrap_or(""), label_cols),
        caret: None,
    }
}

/// The box around `lines` rows as [`frame`] makes it, or, when they are more
/// than fit, around as many as do, its footer then starting with
/// [`SCROLL_FOOTER`]. `None` when the area it is placed in is smaller than
/// [`MIN_SCROLL`].
fn scrolling_frame(
    content: &Content,
    text_cols: u16,
    lines: usize,
    screen: Screen,
    position: BoxPosition,
) -> Option<Panel> {
    let rows = rows_in_sight(lines, screen, position)?;
    if lines <= rows {
        return frame(content, text_cols, lines, screen, position);
    }
    frame(&scrolling(content), text_cols, rows, screen, position)
}

/// How many of `lines` lines a box that scrolls shows at once on `screen` at
/// `position`. `None` when the area it is placed in is smaller than
/// [`MIN_SCROLL`].
pub(super) fn rows_in_sight(lines: usize, screen: Screen, position: BoxPosition) -> Option<usize> {
    let area = screen.area(position);
    if area.cols < MIN_SCROLL.cols || area.rows < MIN_SCROLL.rows {
        return None;
    }
    Some(lines.min(usize::from(area.rows - 2)))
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

/// The last of `lines`, by index, and the column just after its text.
fn caret_after(lines: &[String]) -> Option<(usize, u16)> {
    let last = lines.last()?;
    Some((lines.len() - 1, u16::try_from(text_width(last)).ok()?))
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
    let rect = Rect {
        col: 0,
        row: 0,
        cols: client.cols,
        rows: client.rows,
    };
    Some(empty_panel(content, rect))
}

impl Panel {
    /// How many lines the body has, those out of sight included.
    pub(crate) fn lines(&self) -> usize {
        self.body.len()
    }

    /// It with `body`, in which `row_lines` are the lines of each row that can
    /// be highlighted and `caret` is where the cursor shows.
    pub(super) fn with_rows(
        self,
        body: Vec<Vec<Cell>>,
        row_lines: Vec<Range<usize>>,
        caret: Option<(usize, u16)>,
    ) -> Panel {
        Panel {
            body,
            row_lines,
            caret,
            ..self
        }
    }

    /// The body lines of row `at` of those that can be highlighted.
    pub(crate) fn lines_of_row(&self, at: usize) -> Option<Range<usize>> {
        self.row_lines.get(at).cloned()
    }

    /// Which of the rows that can be highlighted has body line `line`.
    pub(crate) fn row_of_line(&self, line: usize) -> Option<usize> {
        self.row_lines
            .iter()
            .position(|lines| lines.contains(&line))
    }

    /// Shows the body from the line `scroll` says.
    pub(crate) fn scroll_to(&mut self, scroll: Scroll) {
        self.top = scroll.top;
    }

    /// The body lines in sight.
    fn in_sight(&self) -> &[Vec<Cell>] {
        let below = self.body.get(self.top..).unwrap_or_default();
        &below[..below.len().min(usize::from(self.body_size().rows))]
    }

    /// The client's row and column where the cursor shows, for a box that
    /// takes a line of text; `None` while that line is out of sight.
    fn caret(&self) -> Option<(u16, u16)> {
        let (line, col) = self.caret?;
        let row = u16::try_from(line.checked_sub(self.top)?).ok()?;
        (row < self.body_size().rows).then_some((self.rect.row + 1 + row, self.rect.col + 2 + col))
    }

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
    /// [`draw_panel`] draws it.
    fn fits(&self, size: Size) -> bool {
        let rect = self.rect;
        usize::from(rect.col) + usize::from(rect.cols) <= usize::from(size.cols)
            && usize::from(rect.row) + usize::from(rect.rows) <= usize::from(size.rows)
    }

    /// The columns of `row` that [`draw_panel`] changes when it draws the
    /// panel over `grid`; `None` if it leaves the row alone.
    pub(crate) fn columns_on(&self, grid: &Grid, row: u16) -> Option<Range<u16>> {
        let rows = self.rect.row..self.rect.row.saturating_add(self.rect.rows);
        (self.fits(grid.size) && rows.contains(&row)).then(|| changed_columns(grid, self.rect, row))
    }

    /// The row of the body, counted from its first on screen, at the
    /// client's `col` and `row`; `None` on the frame and outside it.
    pub(crate) fn body_row_at(&self, col: u16, row: u16) -> Option<usize> {
        let rect = self.rect;
        let inside = rect.col + 1..rect.right().saturating_sub(1);
        let rows = rect.row + 1..rect.bottom().saturating_sub(1);
        (inside.contains(&col) && rows.contains(&row)).then(|| usize::from(row - rows.start))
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

/// Draws `panel` over `grid`, a grid of the client's size, and nothing else:
/// the cursor and modes stay as they are. A wide character cut by the box's
/// left or right edge is blanked, so no half is left beneath it. A panel
/// that does not fit the grid, as when the client has shrunk since it was
/// laid out, is not drawn.
pub(crate) fn draw_panel(grid: &mut Grid, panel: &Panel, look: &Look) {
    if !panel.fits(grid.size) {
        return;
    }
    let rect = panel.rect;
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
    draw_body(grid, rect, panel.in_sight());
}

/// Draws `panel` as [`draw_panel`] does, and hides the cursor, or for a box
/// that takes a line of text puts the terminal's own cursor after the text,
/// and asks the host to bracket pastes, so a paste cannot pass for a key while
/// the box is up. When the panel does not fit the grid, so is not drawn, the
/// cursor is still hidden and pastes are still bracketed.
pub(crate) fn overlay_float(grid: &mut Grid, panel: &Panel, look: &Look) {
    draw_panel(grid, panel, look);
    take_cursor(grid);
    if let Some((row, col)) = panel.caret().filter(|_| panel.fits(grid.size)) {
        grid.cursor = Cursor {
            row,
            col,
            visible: true,
            style: CursorStyle::default(),
        };
    }
}

/// Hides the cursor of `grid` and asks the host to bracket pastes, as for
/// any box that takes the client's keys: nothing typed goes to the pane, and
/// a paste cannot pass for a key.
fn take_cursor(grid: &mut Grid) {
    grid.cursor.visible = false;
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

/// Copies `body`, the rows in sight, into the box, inside the frame and one blank.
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

    use super::super::tests::{RED, at, snapshot, span, text};
    use super::super::{MESSAGE_STYLE, View, compose};
    use super::*;
    use crate::floating::{MAX_BODY_CHARS, Scroll};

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
        assert_eq!(
            empty.caret(),
            Some((empty.rect.row + 1, empty.rect.col + 2))
        );
        let plain = centred(&Content::new("", "hi", None), Size::new(10, 3)).unwrap();
        assert_eq!(plain.caret(), None);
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
            panel.caret(),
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

    /// Thirty numbered lines, `line 0` to `line 29`.
    fn thirty_lines() -> Content {
        let lines: Vec<String> = (0..30).map(|n| format!("line {n}")).collect();
        Content::new("Long", &lines.join("\n"), Some("Enter answers"))
    }

    /// The lines of `content` in sight on a client of `size`, scrolled as
    /// `scroll` says in a box that scrolls.
    fn window(content: &Content, size: Size, scroll: Scroll) -> Vec<String> {
        let mut panel = lay_out_scrolling(content, size.into(), BoxPosition::Center).expect("fits");
        panel.scroll_to(scroll);
        let g = drawn(size, &[], &panel, &Look::default());
        let rows = panel.rect.row + 1..panel.rect.bottom() - 1;
        let edge = |c: char| c == '│' || c == ' ';
        rows.map(|row| text(&g, row).trim_matches(edge).to_owned())
            .collect()
    }

    #[test]
    fn a_tall_scrolling_box_shows_a_window_of_its_lines() {
        let size = Size::new(80, 12);
        let content = thirty_lines();
        let panel = lay_out_scrolling(&content, size.into(), BoxPosition::Center).unwrap();
        assert_eq!((panel.lines(), panel.rect.rows), (30, 12));
        let (total, rows) = (panel.lines(), usize::from(panel.body_size().rows));
        let mut scroll = Scroll::default();
        for (lines, top) in [(0, 0), (3, 3), (100, 20), (-1, 19), (-100, 0)] {
            scroll.by(lines, total, rows);
            let expected: Vec<String> = (top..top + 10).map(|n| format!("line {n}")).collect();
            assert_eq!(window(&content, size, scroll), expected, "by {lines}");
        }
        let g = drawn(size, &[], &panel, &Look::default());
        let hint = "─ PgUp/PgDn scroll, Enter answers ─";
        assert!(text(&g, 11).contains(hint), "{}", text(&g, 11));
    }

    #[test]
    fn a_box_that_fits_never_scrolls() {
        let size = Size::new(80, 24);
        let content = Content::new("Short", "a\nb\nc", Some("Enter answers"));
        let panel = lay_out_scrolling(&content, size.into(), BoxPosition::Center).unwrap();
        let fitted = centred(&content, size).unwrap();
        assert_eq!((panel.rect, &panel.footer), (fitted.rect, &fitted.footer));
        let mut scroll = Scroll::default();
        scroll.by(5, panel.lines(), 3);
        assert_eq!(scroll, Scroll { top: 0 });
        scroll.reveal(2, panel.lines(), 3);
        assert_eq!(scroll, Scroll { top: 0 });
    }

    #[test]
    fn a_resize_keeps_the_revealed_line_in_view() {
        let content = thirty_lines();
        let mut scroll = Scroll::default();
        for (rows, top) in [(24, 0), (12, 11), (5, 18), (24, 8), (32, 0)] {
            let size = Size::new(80, rows);
            let panel = lay_out_scrolling(&content, size.into(), BoxPosition::Center).unwrap();
            scroll.reveal(20, panel.lines(), usize::from(panel.body_size().rows));
            assert_eq!(scroll, Scroll { top }, "{rows} rows");
            let shown = window(&content, size, scroll);
            assert!(shown.contains(&"line 20".to_owned()), "{shown:?}");
        }
        scroll.by(100, 30, 10);
        scroll.reveal(4, 30, 10);
        assert_eq!(scroll, Scroll { top: 4 }, "up to a line above");
    }

    #[test]
    fn a_scrolling_box_has_a_least_screen() {
        let shows = |cols, rows| {
            [thirty_lines(), Content::new("", "hi", None)].map(|content| {
                let screen = Size::new(cols, rows).into();
                lay_out_scrolling(&content, screen, BoxPosition::Center).is_some()
            })
        };
        assert_eq!(shows(24, 5), [true, true]);
        assert_eq!(shows(23, 24), [false, false]);
        assert_eq!(shows(80, 4), [false, false]);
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

    /// `spans` as a message box with no footer in the top-right corner of a
    /// client of `size` with no status bar.
    fn notice(spans: &[Span], size: Size) -> Option<Panel> {
        lay_out_notice(spans, labels(None), size.into(), BoxPosition::TopRight)
    }

    /// The labels of a person's message with `footer`.
    fn labels(footer: Option<&str>) -> NoticeLabels<'_> {
        NoticeLabels {
            title: "Message",
            title_needs: 0,
            footer,
        }
    }

    #[test]
    fn a_notice_is_titled_and_drawn_in_its_styles() {
        let size = Size::new(40, 6);
        let spans = [span(MESSAGE_STYLE, "a warm "), span(RED, "red message")];
        let panel = notice(&spans, size).expect("fits");
        let g = drawn(size, &[], &panel, &Look::default());
        assert_eq!(text(&g, 0).trim_start(), "╭─ Message ──────────╮");
        assert_eq!(text(&g, 1).trim_start(), "│ a warm red message │");
        assert_eq!(text(&g, 2).trim_start(), "╰────────────────────╯");
        assert_eq!((at(&g, 1, 25).ch, at(&g, 1, 25).fg), ('m', Color::Default));
        assert_eq!((at(&g, 1, 27).ch, at(&g, 1, 27).fg), ('r', RED.fg));
        let empty = notice(&[], size).expect("fits");
        assert_eq!((empty.rect.cols, empty.rect.rows), (9 + SIDES, 3));
    }

    #[test]
    fn a_notice_shows_a_footer_only_when_it_has_one() {
        let size = Size::new(80, 24);
        let spans = [span(MESSAGE_STYLE, "hi")];
        let bare = notice(&spans, size).expect("fits");
        assert_eq!(bare.rect.cols, 9 + SIDES, "as wide as its title");
        let g = drawn(size, &[], &bare, &Look::default());
        assert_eq!(text(&g, 2).trim_start(), "╰───────────╯");
        let footer = labels(Some("any key closes"));
        let closed =
            lay_out_notice(&spans, footer, size.into(), BoxPosition::BottomLeft).expect("fits");
        assert_eq!(closed.rect.cols, 16 + SIDES, "as wide as its footer");
        assert_eq!((closed.rect.col, closed.rect.row), (0, 21));
        let g = drawn(size, &[], &closed, &Look::default());
        assert_eq!(text(&g, 23).trim_end(), "╰─ any key closes ─╯");
    }

    #[test]
    fn a_notice_is_at_most_half_the_client_but_not_under_24_columns() {
        let long = [span(MESSAGE_STYLE, &"word ".repeat(30))];
        let shape = |cols| {
            let panel = notice(&long, Size::new(cols, 50)).expect("fits");
            (panel.rect.col, panel.rect.cols)
        };
        assert_eq!(shape(100), (50, 50));
        assert_eq!(shape(48), (24, 24));
        assert_eq!(shape(30), (6, 24));
        assert_eq!(shape(20), (2, 18), "the widest a box may be");
    }

    #[test]
    fn a_notice_too_tall_at_half_the_width_takes_all_of_it_or_none() {
        let long = [span(MESSAGE_STYLE, &"word ".repeat(30))];
        let rows = |rows| notice(&long, Size::new(80, rows)).map(|p| (p.rect.cols, p.rect.rows));
        assert_eq!(rows(7), Some((40, 7)));
        assert_eq!(rows(6), Some((78, 5)));
        assert_eq!(rows(4), None);
    }

    #[test]
    fn a_notice_marks_hidden_characters_and_starts_a_row_at_a_newline() {
        let spans = [
            span(MESSAGE_STYLE, "a\u{1b}\u{202e}"),
            span(RED, "\u{200b}b\nc"),
        ];
        let panel = notice(&spans, Size::new(80, 24)).expect("fits");
        let shape = |row: &[Cell]| -> Vec<(char, bool)> {
            row.iter().map(|c| (c.ch, c.fg == RED.fg)).collect()
        };
        let hidden = '\u{FFFD}';
        assert_eq!(
            shape(&panel.body[0]),
            [
                ('a', false),
                (hidden, false),
                (hidden, false),
                (hidden, true),
                ('b', true)
            ]
        );
        assert_eq!(shape(&panel.body[1]), [('c', true)]);
        assert_eq!(panel.body.len(), 2);
    }

    #[test]
    fn a_notice_bounds_all_its_spans_together() {
        let half = "x".repeat(MAX_BODY_CHARS / 2);
        let size = Size::new(80, 24);
        let full = [span(MESSAGE_STYLE, &half), span(RED, &half)];
        let panel = notice(&full, size).expect("fits");
        assert_eq!(body_shown(&panel), "x".repeat(MAX_BODY_CHARS));
        let over = [full.as_slice(), &[span(MESSAGE_STYLE, "y")]].concat();
        let panel = notice(&over, size).expect("fits");
        let shown = format!("{}…", "x".repeat(MAX_BODY_CHARS - 1));
        assert_eq!(body_shown(&panel), shown);
        let red = panel.body.iter().flatten().filter(|c| c.fg == RED.fg);
        assert_eq!(red.count(), MAX_BODY_CHARS / 2);
    }

    #[test]
    fn drawing_a_panel_leaves_the_cursor_and_modes_alone() {
        let size = Size::new(30, 6);
        let mut g = compose(
            size,
            &View::single(snapshot(size, &["pane"])),
            &Look::default(),
        );
        g.cursor.row = 1;
        g.cursor.col = 28;
        g.cursor.visible = true;
        let (cursor, modes) = (g.cursor, g.modes);
        assert!(!modes.bracketed_paste);
        let panel = notice(&[span(RED, "hi")], size).expect("fits");
        draw_panel(&mut g, &panel, &Look::default());
        assert!(text(&g, 1).contains("│ hi"), "the box is drawn");
        assert_eq!(g.cursor, cursor);
        assert_eq!(g.modes, modes);
    }
}
