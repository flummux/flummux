//! Composes a window's panes and the borders between them into one grid,
//! and fits that grid to a client's screen.

use flummux_protocol::{Cell, CellWidth, Cursor, Size};

use super::Grid;
use super::glyphs::{Neighbours, glyph};
use super::highlight::Pulse;
use super::scroll_marker::overlay_scroll_marker;
use super::style::Look;
use crate::command::Axis;
use crate::layout::{Rect, Separator};
use crate::screen::Snapshot;

/// One pane's place in the window and what it shows.
pub(crate) struct PaneView {
    /// Where the pane sits in the window.
    pub(crate) rect: Rect,
    /// What the pane currently shows.
    pub(crate) snapshot: Snapshot,
    /// A highlight that pulses over the border colour around this pane.
    pub(crate) border: Option<Pulse>,
    /// How far back into history the pane is scrolled and how much history
    /// it has, when it is scrolled at all.
    pub(crate) scroll: Option<(usize, usize)>,
}

/// Everything needed to draw one window.
pub(crate) struct View {
    /// The panes to draw.
    pub(crate) panes: Vec<PaneView>,
    /// The borders between them.
    pub(crate) separators: Vec<Separator>,
    /// The index in `panes` of the pane that has focus.
    pub(crate) active: usize,
    /// The size of the window, which the panes and borders are laid out in.
    pub(crate) size: Size,
}

impl View {
    /// A window of one pane, the size of its snapshot, with no borders.
    pub(crate) fn single(snapshot: Snapshot) -> Self {
        let size = snapshot.size;
        Self {
            panes: vec![PaneView {
                rect: Rect {
                    col: 0,
                    row: 0,
                    cols: size.cols,
                    rows: size.rows,
                },
                snapshot,
                border: None,
                scroll: None,
            }],
            separators: Vec::new(),
            active: 0,
            size,
        }
    }
}

/// What a cell of a client's screen outside the window shows: a `·` in the
/// border style, as tmux fills it.
const OUTSIDE: char = '\u{b7}';

/// Where a `client`-sized screen starts in a `window`-sized window whose
/// active pane's cursor is at `cursor`, column then row, by tmux's rule for
/// each axis: from the window's start while the cursor is within the
/// client's extent of it, at its end once the cursor is within that of the
/// end, else with the cursor in the middle.
pub(crate) fn window_offset(client: Size, window: Size, cursor: (u16, u16)) -> (u16, u16) {
    let axis = |client: u16, window: u16, cursor: u16| {
        if window <= client || cursor < client {
            0
        } else if cursor > window - client {
            window - client
        } else {
            cursor - client / 2
        }
    };
    (
        axis(client.cols, window.cols, cursor.0),
        axis(client.rows, window.rows, cursor.1),
    )
}

/// Draws `view` into a `client`-sized grid: the window
/// ([`compose_window`]), fitted to the client around its cursor
/// ([`fit_window`]).
pub(crate) fn compose(client: Size, view: &View, look: &Look) -> Grid {
    fit_window(compose_window(view, look), client, look).0
}

/// Draws `view` into a grid the size of its window.
///
/// Panes are clipped to their rectangle and to the window, and cells their
/// snapshot does not cover are blank. Borders are drawn as `look` says. The
/// cursor is the active pane's, in window coordinates, hidden when it falls
/// outside its pane or the window.
pub(crate) fn compose_window(view: &View, look: &Look) -> Grid {
    let size = view.size;
    let mut cells = vec![Cell::blank(); size.area()];
    for pane in &view.panes {
        blit_pane(&mut cells, size, pane);
        if let Some((offset, history)) = pane.scroll {
            overlay_scroll_marker(&mut cells, size, pane.rect, offset, history);
        }
    }
    let active = view.panes.get(view.active);
    draw_borders(&mut cells, size, view, look);
    Grid {
        size,
        cells,
        cursor: active.map_or_else(hidden_cursor, |p| pane_cursor(size, p)),
        modes: active.map(|p| p.snapshot.modes).unwrap_or_default(),
    }
}

/// Fits a window's grid to a `client`-sized screen at the offset
/// [`window_offset`] gives for the window's cursor, returning the fitted
/// grid and that offset.
pub(crate) fn fit_window(window: Grid, client: Size, look: &Look) -> (Grid, (u16, u16)) {
    let cursor = (window.cursor.col, window.cursor.row);
    let offset = window_offset(client, window.size, cursor);
    (fit_to_client(window, client, offset, look), offset)
}

/// The `client`-sized part of `window` that starts at `offset`, its cells
/// moved out of `window`. Cells past the window's edge are [`OUTSIDE`] in
/// `look`'s border style; half of a wide character cut by the client's edge
/// is blank. The cursor moves with the window and is hidden outside the
/// client.
pub(crate) fn fit_to_client(
    mut window: Grid,
    client: Size,
    offset: (u16, u16),
    look: &Look,
) -> Grid {
    if window.size == client && offset == (0, 0) {
        return window;
    }
    let outside = outside_cell(look);
    let mut cells = Vec::with_capacity(client.area());
    for row in 0..client.rows {
        let start = cells.len();
        for col in 0..client.cols {
            let (col, row) = (col.saturating_add(offset.0), row.saturating_add(offset.1));
            let cell = if col < window.size.cols && row < window.size.rows {
                let index = usize::from(row) * usize::from(window.size.cols) + usize::from(col);
                std::mem::take(&mut window.cells[index])
            } else {
                outside.clone()
            };
            cells.push(cell);
        }
        blank_cut_halves(&mut cells[start..]);
    }
    Grid {
        size: client,
        cells,
        cursor: shifted_cursor(window.cursor, client, offset),
        modes: window.modes,
    }
}

/// A cell outside the window.
fn outside_cell(look: &Look) -> Cell {
    Cell {
        ch: OUTSIDE,
        fg: look.border.fg,
        bg: look.border.bg,
        attrs: look.border.attrs,
        ..Cell::blank()
    }
}

/// Blanks the half of a wide character that lost its partner to an edge
/// of `row`; the protocol requires the halves together.
fn blank_cut_halves(row: &mut [Cell]) {
    if let Some(first) = row.first_mut().filter(|c| c.width == CellWidth::WideSpacer) {
        *first = Cell::blank();
    }
    if let Some(last) = row.last_mut().filter(|c| c.width == CellWidth::Wide) {
        *last = Cell::blank();
    }
}

/// `cursor`, in window coordinates, on a `client`-sized screen that starts
/// at `offset` in the window: hidden when it falls outside it.
fn shifted_cursor(cursor: Cursor, client: Size, offset: (u16, u16)) -> Cursor {
    match (
        cursor.col.checked_sub(offset.0),
        cursor.row.checked_sub(offset.1),
    ) {
        (Some(col), Some(row)) => Cursor {
            row,
            col,
            visible: cursor.visible && col < client.cols && row < client.rows,
        },
        _ => hidden_cursor(),
    }
}

/// A cursor that is not drawn.
fn hidden_cursor() -> Cursor {
    Cursor {
        row: 0,
        col: 0,
        visible: false,
    }
}

/// The pane's cursor in the coordinates of a `window`-sized window, shown
/// only inside the pane and the window.
fn pane_cursor(window: Size, pane: &PaneView) -> Cursor {
    let local = pane.snapshot.cursor;
    let row = pane.rect.row.saturating_add(local.row);
    let col = pane.rect.col.saturating_add(local.col);
    let inside = local.row < pane.rect.rows
        && local.col < pane.rect.cols
        && local.row < pane.snapshot.size.rows
        && local.col < pane.snapshot.size.cols
        && row < window.rows
        && col < window.cols;
    Cursor {
        row,
        col,
        visible: local.visible && inside,
    }
}

/// Copies the part of a pane's snapshot that fits its rectangle and a
/// `window`-sized grid.
fn blit_pane(cells: &mut [Cell], window: Size, pane: &PaneView) {
    let (rect, snap) = (pane.rect, &pane.snapshot);
    let window_cols = usize::from(window.cols);
    let snap_cols = usize::from(snap.size.cols);
    let visible_cols = window.cols.saturating_sub(rect.col);
    let width = usize::from(rect.cols.min(snap.size.cols).min(visible_cols));
    let height = rect
        .rows
        .min(snap.size.rows)
        .min(window.rows.saturating_sub(rect.row));
    if width == 0 {
        return;
    }
    for row in 0..usize::from(height) {
        let src = &snap.cells[row * snap_cols..row * snap_cols + width];
        let start = (usize::from(rect.row) + row) * window_cols + usize::from(rect.col);
        let dst = &mut cells[start..start + width];
        dst.clone_from_slice(src);
        // A `Wide` in the last copied column lost its spacer; the protocol
        // requires them together.
        if dst[width - 1].width == CellWidth::Wide {
            dst[width - 1] = Cell::blank();
        }
    }
}

/// Draws every separator cell in the active style when it belongs to the
/// active pane and the ordinary style otherwise.
fn draw_borders(cells: &mut [Cell], window: Size, view: &View, look: &Look) {
    for sep in &view.separators {
        for row in sep.rect.row..sep.rect.bottom().min(window.rows) {
            for col in sep.rect.col..sep.rect.right().min(window.cols) {
                let index = usize::from(row) * usize::from(window.cols) + usize::from(col);
                let mut cell = Cell::blank();
                cell.ch = border_glyph(&view.separators, look, sep.axis, col, row);
                let mut style = if is_active_border(view, sep.axis, col, row) {
                    look.active_border
                } else {
                    look.border
                };
                if let Some(pulse) = highlight_at(view, sep.axis, col, row) {
                    style = pulse.style(style);
                }
                cell.fg = style.fg;
                cell.bg = style.bg;
                cell.attrs = style.attrs;
                cells[index] = cell;
            }
        }
    }
}

/// Whether the border cell at `col`, `row` is drawn in the active colour.
///
/// A window of exactly two panes shares one border between them, which is
/// split in half so that each pane owns one half (see [`two_pane_owner`]).
/// With more panes, every border cell next to the active pane is coloured.
fn is_active_border(view: &View, axis: Axis, col: u16, row: u16) -> bool {
    match two_pane_owner(view, axis, col, row) {
        Some(owner) => owner == view.active,
        None => view
            .panes
            .get(view.active)
            .is_some_and(|pane| grown(pane.rect).contains(col, row)),
    }
}

/// The pane that owns the border cell at `col`, `row` in a two-pane window,
/// chosen as tmux does: on a vertical border the left pane owns the upper
/// half (rows up to the window's middle row) and the right pane the rest;
/// on a horizontal border the top pane owns the left half and the bottom
/// pane the rest. `None` when the window does not have exactly two panes.
fn two_pane_owner(view: &View, axis: Axis, col: u16, row: u16) -> Option<usize> {
    let [a, b] = view.panes.as_slice() else {
        return None;
    };
    let window_cols = a.rect.right().max(b.rect.right());
    let window_rows = a.rect.bottom().max(b.rect.bottom());
    let (a_first, first_half) = match axis {
        Axis::LeftRight => (a.rect.col < b.rect.col, row <= window_rows / 2),
        Axis::TopBottom => (a.rect.row < b.rect.row, col <= window_cols / 2),
    };
    Some(usize::from(a_first != first_half))
}

/// The highlight drawn on the cell at `col`, `row`: of the panes whose grown
/// rectangles cover it, taken in order, each one that [`Pulse::wins_over`]
/// the highlight so far replaces it, given which pane owns the cell in a
/// two-pane window (see [`two_pane_owner`]).
fn highlight_at(view: &View, axis: Axis, col: u16, row: u16) -> Option<Pulse> {
    let owner = two_pane_owner(view, axis, col, row);
    view.panes
        .iter()
        .enumerate()
        .filter(|(_, pane)| grown(pane.rect).contains(col, row))
        .filter_map(|(index, pane)| Some((pane.border?, index)))
        .reduce(|earlier, (pulse, index)| {
            let owns = owner.map(|owner| owner == index);
            if pulse.wins_over(earlier.0, owns) {
                (pulse, index)
            } else {
                earlier
            }
        })
        .map(|(pulse, _)| pulse)
}

/// `rect` extended by one cell on every side.
fn grown(rect: Rect) -> Rect {
    let col = rect.col.saturating_sub(1);
    let row = rect.row.saturating_sub(1);
    Rect {
        col,
        row,
        cols: rect.right().saturating_add(1) - col,
        rows: rect.bottom().saturating_add(1) - row,
    }
}

/// Whether any separator covers the cell at `col`, `row`.
fn is_border(separators: &[Separator], col: Option<u16>, row: Option<u16>) -> bool {
    match (col, row) {
        (Some(c), Some(r)) => separators.iter().any(|s| s.rect.contains(c, r)),
        _ => false,
    }
}

/// The glyph for the border cell at `col`, `row`, chosen by which
/// neighbours are border cells.
fn border_glyph(separators: &[Separator], look: &Look, axis: Axis, col: u16, row: u16) -> char {
    let near = Neighbours::NONE
        .with(
            Neighbours::UP,
            is_border(separators, Some(col), row.checked_sub(1)),
        )
        .with(
            Neighbours::DOWN,
            is_border(separators, Some(col), row.checked_add(1)),
        )
        .with(
            Neighbours::LEFT,
            is_border(separators, col.checked_sub(1), Some(row)),
        )
        .with(
            Neighbours::RIGHT,
            is_border(separators, col.checked_add(1), Some(row)),
        );
    glyph(look.lines, near, axis)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{at, snapshot, text};
    use super::super::*;
    use super::*;
    use flummux_config::BorderLines;
    use flummux_protocol::{Attrs, CellWidth, Color, TermModes};

    /// The default look's active border colour (palette green).
    const ACTIVE_BORDER: Color = Color::Indexed(2);

    /// Composes `view` with the default look.
    fn draw(client: Size, view: &View) -> Grid {
        compose(client, view, &Look::default())
    }

    fn r(col: u16, row: u16, cols: u16, rows: u16) -> Rect {
        Rect {
            col,
            row,
            cols,
            rows,
        }
    }

    fn snap(cols: u16, rows: u16, text: &[&str]) -> Snapshot {
        snapshot(Size::new(cols, rows), text)
    }

    fn pane(rect: Rect, snapshot: Snapshot) -> PaneView {
        PaneView {
            rect,
            snapshot,
            border: None,
            scroll: None,
        }
    }

    fn sep(rect: Rect, axis: Axis) -> Separator {
        Separator { rect, axis }
    }

    /// A left pane beside two stacked panes; `active` indexes them in that
    /// order.
    fn three(active: usize) -> View {
        View {
            panes: vec![
                pane(r(0, 0, 3, 5), snap(3, 5, &[])),
                pane(r(4, 0, 3, 2), snap(3, 2, &[])),
                pane(r(4, 3, 3, 2), snap(3, 2, &[])),
            ],
            separators: vec![
                sep(r(3, 0, 1, 5), Axis::LeftRight),
                sep(r(4, 2, 3, 1), Axis::TopBottom),
            ],
            active,
            size: Size::new(7, 5),
        }
    }

    /// A `window`-sized window holding one pane, at `rect`.
    fn one(window: Size, rect: Rect, snapshot: Snapshot) -> View {
        View {
            panes: vec![pane(rect, snapshot)],
            separators: Vec::new(),
            active: 0,
            size: window,
        }
    }

    #[test]
    fn one_pane_view_pads_and_clips_like_m1() {
        let g = draw(Size::new(6, 3), &View::single(snap(4, 2, &["ab"])));
        assert_eq!(text(&g, 0), "ab  ··");
        assert_eq!(text(&g, 2), "······");

        let mut pane = snap(8, 4, &[]);
        pane.cursor = Cursor {
            row: 1,
            col: 6,
            visible: true,
        };
        let panned = draw(Size::new(4, 4), &View::single(pane.clone()));
        let at_the_cursor = Cursor {
            row: 1,
            col: 2,
            visible: true,
        };
        assert_eq!(panned.cursor, at_the_cursor, "the view pans to the cursor");
        assert!(draw(Size::new(8, 4), &View::single(pane)).cursor.visible);

        let mut pane = snap(4, 1, &[]);
        pane.cells[1].width = CellWidth::Wide;
        pane.cells[2].width = CellWidth::WideSpacer;
        let g = draw(Size::new(2, 1), &View::single(pane));
        assert_eq!(*at(&g, 0, 1), Cell::blank());

        for (pc, pr, cc, cr) in sizes() {
            let g = draw(Size::new(cc, cr), &View::single(snap(pc, pr, &["xyz"])));
            assert_eq!(g.cells.len(), g.size.area());
            let _ = diff(Some(&g), &g);
            let _ = diff(None, &g);
        }
        // Wire data is deserialised unclamped, so a zero-width client must
        // still not panic.
        for rows in 0..=3 {
            let g = draw(Size { cols: 0, rows }, &View::single(snap(3, 2, &["xyz"])));
            assert_eq!(g.cells.len(), 0);
        }
    }

    fn sizes() -> impl Iterator<Item = (u16, u16, u16, u16)> {
        let r = 1..=4u16;
        r.clone().flat_map(move |a| {
            let r = r.clone();
            r.clone().flat_map(move |b| {
                let r = r.clone();
                r.clone()
                    .flat_map(move |c| r.clone().map(move |d| (a, b, c, d)))
            })
        })
    }

    #[test]
    fn side_by_side_panes_with_a_border() {
        let view = View {
            panes: vec![
                pane(r(0, 0, 5, 2), snap(5, 2, &["ab"])),
                pane(r(6, 0, 4, 2), snap(4, 2, &["cd"])),
            ],
            separators: vec![sep(r(5, 0, 1, 2), Axis::LeftRight)],
            active: 0,
            size: Size::new(10, 2),
        };
        let g = draw(Size::new(10, 2), &view);
        assert_eq!(text(&g, 0), "ab   │cd  ");
        assert_eq!(at(&g, 1, 5).ch, '│');
    }

    #[test]
    fn junctions_join_separators() {
        let g = draw(Size::new(7, 5), &three(0));
        assert_eq!(at(&g, 2, 3).ch, '├');
        assert!((4..7).all(|c| at(&g, 2, c).ch == '─'));
        assert_eq!(at(&g, 0, 3).ch, '│');
    }

    #[test]
    fn isolated_separator_cell_uses_its_axis() {
        let mut view = one(Size::new(3, 1), r(0, 0, 1, 1), snap(1, 1, &[]));
        view.separators = vec![sep(r(1, 0, 1, 1), Axis::LeftRight)];
        assert_eq!(at(&draw(Size::new(3, 1), &view), 0, 1).ch, '│');
        view.separators = vec![sep(r(0, 1, 1, 1), Axis::TopBottom)];
        view.size = Size::new(1, 3);
        assert_eq!(at(&draw(Size::new(1, 3), &view), 1, 0).ch, '─');
    }

    #[test]
    fn active_border_is_green_only_next_to_active_pane() {
        let g = draw(Size::new(7, 5), &three(2));
        assert!((2..5).all(|row| at(&g, row, 3).fg == ACTIVE_BORDER));
        assert!((4..7).all(|col| at(&g, 2, col).fg == ACTIVE_BORDER));
        assert_eq!(at(&g, 3, 0).fg, Color::Default);
        assert_eq!(at(&g, 0, 3).fg, Color::Default);
    }

    /// Two panes side by side in a 7x5 window with the border in column 3.
    fn two_across(active: usize) -> View {
        let mut view = side_by_side(None, None);
        view.active = active;
        view
    }

    /// Two panes stacked in a 7x5 window with the border in row 2.
    fn two_stacked(active: usize) -> View {
        View {
            panes: vec![
                pane(r(0, 0, 7, 2), snap(7, 2, &[])),
                pane(r(0, 3, 7, 2), snap(7, 2, &[])),
            ],
            separators: vec![sep(r(0, 2, 7, 1), Axis::TopBottom)],
            active,
            size: Size::new(7, 5),
        }
    }

    /// The rows (or columns) of the shared border drawn in the active colour.
    fn green(
        g: &Grid,
        cells: std::ops::Range<u16>,
        at_cell: impl Fn(u16) -> (u16, u16),
    ) -> Vec<u16> {
        cells
            .filter(|&i| {
                let (row, col) = at_cell(i);
                at(g, row, col).fg == ACTIVE_BORDER
            })
            .collect()
    }

    #[test]
    fn two_panes_side_by_side_share_the_border_half_each() {
        let left = draw(Size::new(7, 5), &two_across(0));
        assert_eq!(green(&left, 0..5, |row| (row, 3)), [0, 1, 2]);
        let right = draw(Size::new(7, 5), &two_across(1));
        assert_eq!(green(&right, 0..5, |row| (row, 3)), [3, 4]);
    }

    #[test]
    fn two_stacked_panes_share_the_border_half_each() {
        let top = draw(Size::new(7, 5), &two_stacked(0));
        assert_eq!(green(&top, 0..7, |col| (2, col)), [0, 1, 2, 3]);
        let bottom = draw(Size::new(7, 5), &two_stacked(1));
        assert_eq!(green(&bottom, 0..7, |col| (2, col)), [4, 5, 6]);
    }

    #[test]
    fn the_half_border_uses_the_window_not_the_clipped_client() {
        let g = draw(Size::new(7, 3), &two_across(1));
        assert_eq!(green(&g, 0..3, |row| (row, 3)), Vec::<u16>::new());
        let g = draw(Size::new(7, 3), &two_across(0));
        assert_eq!(green(&g, 0..3, |row| (row, 3)), [0, 1, 2]);
    }

    const HIGHLIGHT_FG: Color = Color::Indexed(3);
    const OTHER_FG: Color = Color::Indexed(5);

    /// A pulse in `colour` at `age`: at age 0 it is fully highlighted and bold.
    const fn pulse(colour: Color, age: u64) -> Pulse {
        Pulse {
            options: PulseOptions {
                colour: true,
                brightness: true,
                highlight: colour,
            },
            age,
            length: PULSE_TICKS,
            requested: false,
        }
    }

    const HIGHLIGHT: Pulse = pulse(HIGHLIGHT_FG, 0);
    const OTHER: Pulse = pulse(OTHER_FG, 0);

    fn side_by_side(left: Option<Pulse>, right: Option<Pulse>) -> View {
        let mut view = View {
            panes: vec![
                pane(r(0, 0, 3, 5), snap(3, 5, &[])),
                pane(r(4, 0, 3, 5), snap(3, 5, &[])),
            ],
            separators: vec![sep(r(3, 0, 1, 5), Axis::LeftRight)],
            active: 0,
            size: Size::new(7, 5),
        };
        view.panes[0].border = left;
        view.panes[1].border = right;
        view
    }

    #[test]
    fn highlighted_pane_border_overrides_active_green() {
        let g = draw(Size::new(7, 5), &side_by_side(None, Some(HIGHLIGHT)));
        for row in 0..5 {
            let cell = at(&g, row, 3);
            assert_eq!((cell.fg, cell.attrs), (HIGHLIGHT_FG, Attrs::BOLD));
        }
        let g = draw(Size::new(7, 5), &side_by_side(None, None));
        assert!((0..=2).all(|row| at(&g, row, 3).fg == ACTIVE_BORDER));
        assert!((0..5).all(|row| at(&g, row, 3).attrs == Attrs::EMPTY));
    }

    #[test]
    fn highlight_applies_to_the_active_pane_itself() {
        let g = draw(Size::new(7, 5), &side_by_side(Some(HIGHLIGHT), None));
        assert!((0..5).all(|row| at(&g, row, 3).fg == HIGHLIGHT_FG));
    }

    #[test]
    fn pulse_fades_to_each_border_cells_own_colour() {
        let g = draw(
            Size::new(7, 5),
            &side_by_side(Some(pulse(HIGHLIGHT_FG, 5)), None),
        );
        assert!((0..=2).all(|row| at(&g, row, 3).fg == ACTIVE_BORDER));
        assert!((3..5).all(|row| at(&g, row, 3).fg == Color::Default));
    }

    #[test]
    fn highlight_stays_inside_its_own_grown_rect() {
        let mut view = three(0);
        view.panes[2].border = Some(HIGHLIGHT);
        let g = draw(Size::new(7, 5), &view);
        assert_eq!(at(&g, 3, 3).fg, HIGHLIGHT_FG);
        assert!((4..7).all(|col| at(&g, 2, col).fg == HIGHLIGHT_FG));
        assert_eq!(at(&g, 0, 3).fg, ACTIVE_BORDER);
        assert_eq!(at(&g, 0, 3).attrs, Attrs::EMPTY);
        assert_eq!(at(&g, 1, 3).fg, ACTIVE_BORDER);
    }

    #[test]
    fn later_highlighted_pane_wins_a_shared_cell() {
        let g = draw(Size::new(7, 5), &side_by_side(Some(HIGHLIGHT), Some(OTHER)));
        assert!((0..5).all(|row| at(&g, row, 3).fg == OTHER_FG));
        let g = draw(Size::new(7, 5), &side_by_side(Some(OTHER), Some(HIGHLIGHT)));
        assert!((0..5).all(|row| at(&g, row, 3).fg == HIGHLIGHT_FG));
    }

    /// A requested highlight in `OTHER_FG`.
    const ASKED: Pulse = Pulse {
        requested: true,
        ..OTHER
    };

    /// The colours of the shared border's cells in `side_by_side`, top down.
    fn shared_column(left: Pulse, right: Pulse) -> Vec<Color> {
        let g = draw(Size::new(7, 5), &side_by_side(Some(left), Some(right)));
        (0..5).map(|row| at(&g, row, 3).fg).collect()
    }

    #[test]
    fn running_activity_wins_every_cell_a_request_shares() {
        for (left, right) in [(HIGHLIGHT, ASKED), (ASKED, HIGHLIGHT)] {
            assert_eq!(
                shared_column(left, right),
                [HIGHLIGHT_FG; 5],
                "{left:?} {right:?}"
            );
        }
    }

    /// Asserts that `a` and `b` each show on their own pane's half of the
    /// shared border, whichever side each is on.
    fn assert_split(a: Pulse, b: Pulse) {
        let (a_fg, b_fg) = (a.options.highlight, b.options.highlight);
        assert_eq!(shared_column(a, b), [a_fg, a_fg, a_fg, b_fg, b_fg]);
        assert_eq!(shared_column(b, a), [b_fg, b_fg, b_fg, a_fg, a_fg]);
    }

    #[test]
    fn a_request_and_a_steady_mark_split_a_two_pane_border() {
        assert_split(ASKED, pulse(HIGHLIGHT_FG, PULSE_TICKS));
    }

    #[test]
    fn running_activity_and_a_steady_mark_split_a_two_pane_border() {
        assert_split(HIGHLIGHT, pulse(OTHER_FG, PULSE_TICKS));
    }

    #[test]
    fn marks_of_one_kind_go_to_the_later_pane() {
        let other_steady = pulse(OTHER_FG, PULSE_TICKS);
        let asked_first = Pulse {
            requested: true,
            ..HIGHLIGHT
        };
        assert_eq!(
            shared_column(pulse(HIGHLIGHT_FG, PULSE_TICKS), other_steady),
            [OTHER_FG; 5]
        );
        assert_eq!(shared_column(asked_first, ASKED), [OTHER_FG; 5]);
    }

    #[test]
    fn a_request_never_hides_a_neighbours_steady_mark() {
        let mut view = three(0);
        view.panes[0].border = Some(ASKED);
        view.panes[1].border = Some(pulse(HIGHLIGHT_FG, PULSE_TICKS));
        let g = draw(Size::new(7, 5), &view);
        assert!((0..3).all(|row| at(&g, row, 3).fg == HIGHLIGHT_FG));
        assert!((3..5).all(|row| at(&g, row, 3).fg == OTHER_FG));
        assert!((4..7).all(|col| at(&g, 2, col).fg == HIGHLIGHT_FG));
    }

    #[test]
    fn beyond_two_panes_activity_and_a_steady_mark_go_to_the_later_pane() {
        let steady = pulse(OTHER_FG, PULSE_TICKS);
        for (first, second, winner) in [
            (HIGHLIGHT, steady, OTHER_FG),
            (steady, HIGHLIGHT, HIGHLIGHT_FG),
        ] {
            let mut view = three(0);
            view.panes[0].border = Some(first);
            view.panes[1].border = Some(second);
            let g = draw(Size::new(7, 5), &view);
            assert!((0..3).all(|row| at(&g, row, 3).fg == winner), "{first:?}");
        }
    }

    #[test]
    fn highlight_without_borders_draws_nothing() {
        let mut highlighted = View::single(snap(4, 2, &["ab"]));
        highlighted.panes[0].border = Some(HIGHLIGHT);
        let plain = View::single(snap(4, 2, &["ab"]));
        assert_eq!(
            draw(Size::new(4, 2), &highlighted),
            draw(Size::new(4, 2), &plain)
        );
    }

    #[test]
    fn cursor_is_offset_into_the_active_pane() {
        let mut s = snap(3, 5, &[]);
        s.cursor = Cursor {
            row: 1,
            col: 2,
            visible: true,
        };
        let g = draw(Size::new(7, 5), &one(Size::new(7, 5), r(4, 0, 3, 5), s));
        assert_eq!(
            g.cursor,
            Cursor {
                row: 1,
                col: 6,
                visible: true
            }
        );
    }

    #[test]
    fn snapshot_larger_than_rect_is_clipped_and_cursor_hidden() {
        let mut s = snap(6, 2, &["abcdef"]);
        s.cursor = Cursor {
            row: 0,
            col: 4,
            visible: true,
        };
        let mut view = one(Size::new(6, 2), r(0, 0, 3, 2), s);
        view.separators = vec![sep(r(3, 0, 1, 2), Axis::LeftRight)];
        let g = draw(Size::new(6, 2), &view);
        assert_eq!(text(&g, 0), "abc│  ");
        assert!(!g.cursor.visible);
    }

    #[test]
    fn wide_char_clipped_at_pane_edge_never_overwrites_border() {
        let mut s = snap(4, 1, &[]);
        s.cells[2].ch = '世';
        s.cells[2].width = CellWidth::Wide;
        s.cells[3].width = CellWidth::WideSpacer;
        let mut view = one(Size::new(4, 1), r(0, 0, 3, 1), s);
        view.separators = vec![sep(r(3, 0, 1, 1), Axis::LeftRight)];
        let g = draw(Size::new(4, 1), &view);
        assert_eq!(*at(&g, 0, 2), Cell::blank());
        assert_eq!(at(&g, 0, 3).ch, '│');
    }

    #[test]
    fn snapshot_smaller_than_rect_is_padded() {
        let g = draw(
            Size::new(4, 2),
            &one(Size::new(4, 2), r(0, 0, 4, 2), snap(2, 1, &["ab"])),
        );
        assert_eq!(*at(&g, 0, 2), Cell::blank());
        assert_eq!(*at(&g, 1, 0), Cell::blank());
        assert_eq!(at(&g, 0, 1).ch, 'b');
    }

    #[test]
    fn modes_come_from_the_active_pane() {
        let mut inactive = snap(2, 1, &[]);
        inactive.modes = TermModes {
            app_cursor: true,
            ..TermModes::default()
        };
        let view = View {
            panes: vec![
                pane(r(0, 0, 2, 1), snap(2, 1, &[])),
                pane(r(3, 0, 2, 1), inactive),
            ],
            separators: vec![sep(r(2, 0, 1, 1), Axis::LeftRight)],
            active: 0,
            size: Size::new(5, 1),
        };
        assert!(!draw(Size::new(5, 1), &view).modes.app_cursor);
    }

    #[test]
    fn active_border_uses_configured_style() {
        let look = Look {
            border: BorderStyle {
                bg: Color::Indexed(7),
                ..BorderStyle::PLAIN
            },
            active_border: BorderStyle {
                fg: Color::Indexed(4),
                bg: Color::Rgb(1, 2, 3),
                attrs: Attrs::ITALIC,
            },
            ..Look::default()
        };
        let g = compose(Size::new(7, 5), &three(2), &look);
        for row in 2..5 {
            let cell = at(&g, row, 3);
            assert_eq!(cell.fg, Color::Indexed(4));
            assert_eq!(cell.bg, Color::Rgb(1, 2, 3));
            assert_eq!(cell.attrs, Attrs::ITALIC);
        }
        let far = at(&g, 0, 3);
        assert_eq!(far.fg, Color::Default);
        assert_eq!(far.bg, Color::Indexed(7));
        assert_eq!(far.attrs, Attrs::EMPTY);
    }

    #[test]
    fn double_lines_are_drawn() {
        let look = Look {
            lines: BorderLines::Double,
            ..Look::default()
        };
        let g = compose(Size::new(7, 5), &three(0), &look);
        assert_eq!(at(&g, 0, 3).ch, '║');
        assert_eq!(at(&g, 2, 3).ch, '╠');
        assert_eq!(at(&g, 2, 5).ch, '═');
    }

    /// `view` with its only pane scrolled `offset` lines into `history`.
    fn scrolled(mut view: View, offset: usize, history: usize) -> View {
        view.panes[0].scroll = Some((offset, history));
        view
    }

    #[test]
    fn scroll_marker_drawn() {
        let rect = r(2, 1, 12, 3);
        let view = scrolled(
            one(Size::new(20, 5), rect, snap(12, 3, &["abcdefghijkl"])),
            7,
            120,
        );
        let grid = draw(Size::new(20, 5), &view);
        assert_eq!(&text(&grid, 1)[2..14], "abcde[7/120]");
        assert!((7..14).all(|col| at(&grid, 1, col).attrs == Attrs::REVERSE));
        assert_eq!(
            at(&grid, 1, 6).attrs,
            Attrs::EMPTY,
            "only the marker is reversed"
        );
        assert_eq!(text(&grid, 2).trim(), "", "other rows are untouched");
    }

    #[test]
    fn scroll_marker_is_cut_to_the_pane_and_the_client() {
        const WIDE: Size = Size { cols: 10, rows: 2 };
        let narrow = scrolled(one(WIDE, r(0, 0, 4, 2), snap(4, 2, &[])), 7, 120);
        assert_eq!(text(&draw(WIDE, &narrow), 0), "[7/1      ");
        let clipped = scrolled(one(WIDE, r(6, 0, 8, 2), snap(8, 2, &[])), 7, 120);
        assert_eq!(text(&draw(WIDE, &clipped), 0), "      [7/1");
        let outside = scrolled(one(WIDE, r(0, 5, 4, 2), snap(4, 2, &[])), 7, 120);
        assert_eq!(text(&draw(WIDE, &outside), 0), " ".repeat(10));
    }

    #[test]
    fn scroll_marker_over_a_wide_character_leaves_no_orphan() {
        let mut pane = snap(8, 1, &[]);
        pane.cells[2].ch = '世';
        pane.cells[2].width = CellWidth::Wide;
        pane.cells[3].width = CellWidth::WideSpacer;
        let window = Size::new(8, 1);
        let grid = draw(window, &scrolled(one(window, r(0, 0, 8, 1), pane), 1, 2));
        assert_eq!(text(&grid, 0).trim(), "[1/2]");
        assert_eq!(at(&grid, 0, 2).width, CellWidth::Normal);
        assert_eq!(at(&grid, 0, 3).width, CellWidth::Normal);
    }

    #[test]
    fn the_offset_follows_tmux() {
        let (client, window) = (Size::new(10, 5), Size::new(30, 20));
        assert_eq!(window_offset(client, window, (3, 2)), (0, 0));
        assert_eq!(window_offset(client, window, (15, 10)), (10, 8));
        assert_eq!(window_offset(client, window, (29, 19)), (20, 15));
        assert_eq!(window_offset(Size::new(40, 30), window, (29, 19)), (0, 0));
    }

    #[test]
    fn a_larger_client_sees_dots_outside_the_window() {
        let look = Look {
            border: BorderStyle {
                bg: Color::Indexed(7),
                ..BorderStyle::PLAIN
            },
            ..Look::default()
        };
        let window = View::single(snap(4, 2, &["abcd", "efgh"]));
        let g = compose(Size::new(6, 3), &window, &look);
        let rows = [text(&g, 0), text(&g, 1), text(&g, 2)];
        assert_eq!(rows, ["abcd··", "efgh··", "······"]);
        for (row, col) in [(0, 4), (0, 5), (1, 5), (2, 0), (2, 5)] {
            let cell = at(&g, row, col);
            assert_eq!(
                (cell.fg, cell.bg, cell.attrs),
                (Color::Default, Color::Indexed(7), Attrs::EMPTY)
            );
        }
        assert_eq!(
            at(&g, 1, 3).bg,
            Color::Default,
            "the window keeps its own colours"
        );
    }

    #[test]
    fn a_smaller_client_sees_the_window_around_the_cursor() {
        let mut pane = snap(10, 6, &["", "", "", "0123456789", "abcdefghij"]);
        pane.cursor = Cursor {
            row: 4,
            col: 8,
            visible: true,
        };
        let g = draw(Size::new(4, 2), &View::single(pane));
        assert_eq!([text(&g, 0), text(&g, 1)], ["6789", "ghij"], "from (6, 3)");
        let cursor = Cursor {
            row: 1,
            col: 2,
            visible: true,
        };
        assert_eq!(g.cursor, cursor);
    }

    #[test]
    fn a_wide_character_cut_by_the_viewport_is_blank() {
        let mut pane = snap(8, 1, &[]);
        for col in [2, 5] {
            pane.cells[col].ch = '世';
            pane.cells[col].width = CellWidth::Wide;
            pane.cells[col + 1].width = CellWidth::WideSpacer;
        }
        pane.cells[4].ch = 'x';
        pane.cursor.col = 4;
        let g = draw(Size::new(3, 1), &View::single(pane));
        assert_eq!(
            *at(&g, 0, 0),
            Cell::blank(),
            "its character is left of the view"
        );
        assert_eq!(at(&g, 0, 1).ch, 'x', "the view starts at column 3");
        assert_eq!(
            *at(&g, 0, 2),
            Cell::blank(),
            "its spacer is right of the view"
        );
    }
}
