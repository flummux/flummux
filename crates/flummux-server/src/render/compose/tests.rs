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
    }
}

fn one(rect: Rect, snapshot: Snapshot) -> View {
    View {
        panes: vec![pane(rect, snapshot)],
        separators: Vec::new(),
        active: 0,
    }
}

#[test]
fn one_pane_view_pads_and_clips_like_m1() {
    let g = draw(Size::new(6, 3), &View::single(snap(4, 2, &["ab"])));
    assert_eq!(text(&g, 0), "ab    ");
    assert!((0..6).all(|c| *at(&g, 2, c) == Cell::blank()));

    let mut pane = snap(8, 4, &[]);
    pane.cursor = Cursor {
        row: 1,
        col: 6,
        visible: true,
    };
    let hidden = draw(Size::new(4, 4), &View::single(pane.clone()));
    assert!(!hidden.cursor.visible);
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
    let mut view = one(r(0, 0, 1, 1), snap(1, 1, &[]));
    view.separators = vec![sep(r(1, 0, 1, 1), Axis::LeftRight)];
    assert_eq!(at(&draw(Size::new(3, 1), &view), 0, 1).ch, '│');
    view.separators = vec![sep(r(0, 1, 1, 1), Axis::TopBottom)];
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
    }
}

/// The rows (or columns) of the shared border drawn in the active colour.
fn green(g: &Grid, cells: std::ops::Range<u16>, at_cell: impl Fn(u16) -> (u16, u16)) -> Vec<u16> {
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
    let g = draw(Size::new(7, 5), &one(r(4, 0, 3, 5), s));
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
    let mut view = one(r(0, 0, 3, 2), s);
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
    let mut view = one(r(0, 0, 3, 1), s);
    view.separators = vec![sep(r(3, 0, 1, 1), Axis::LeftRight)];
    let g = draw(Size::new(4, 1), &view);
    assert_eq!(*at(&g, 0, 2), Cell::blank());
    assert_eq!(at(&g, 0, 3).ch, '│');
}

#[test]
fn snapshot_smaller_than_rect_is_padded() {
    let g = draw(Size::new(4, 2), &one(r(0, 0, 4, 2), snap(2, 1, &["ab"])));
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
    let view = scrolled(one(rect, snap(12, 3, &["abcdefghijkl"])), 7, 120);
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
    let narrow = scrolled(one(r(0, 0, 4, 2), snap(4, 2, &[])), 7, 120);
    assert_eq!(text(&draw(Size::new(10, 2), &narrow), 0), "[7/1      ");
    let clipped = scrolled(one(r(6, 0, 8, 2), snap(8, 2, &[])), 7, 120);
    assert_eq!(text(&draw(Size::new(10, 2), &clipped), 0), "      [7/1");
    let outside = scrolled(one(r(0, 5, 4, 2), snap(4, 2, &[])), 7, 120);
    assert_eq!(text(&draw(Size::new(10, 2), &outside), 0), " ".repeat(10));
}

#[test]
fn scroll_marker_over_a_wide_character_leaves_no_orphan() {
    let mut pane = snap(8, 1, &[]);
    pane.cells[2].ch = '世';
    pane.cells[2].width = CellWidth::Wide;
    pane.cells[3].width = CellWidth::WideSpacer;
    let grid = draw(Size::new(8, 1), &scrolled(one(r(0, 0, 8, 1), pane), 1, 2));
    assert_eq!(text(&grid, 0).trim(), "[1/2]");
    assert_eq!(at(&grid, 0, 2).width, CellWidth::Normal);
    assert_eq!(at(&grid, 0, 3).width, CellWidth::Normal);
}
