use super::*;
use flummux_protocol::{Attrs, Color, Cursor, CursorStyle, MAX_ZEROWIDTH, Size, TermModes};

use crate::format::Span;
use crate::screen::line_cells;

/// Builds a grid of blanks with text written from the start of each row.
fn grid(size: Size, rows: &[&str]) -> Grid {
    let mut g = compose(size, &View::single(snapshot(size, rows)), &Look::default());
    g.cursor.visible = true;
    g
}

/// Builds a snapshot of blanks with text written from the start of each row.
pub(super) fn snapshot(size: Size, rows: &[&str]) -> Snapshot {
    let mut cells = vec![Cell::blank(); size.area()];
    let cols = usize::from(size.cols);
    for (r, text) in rows.iter().enumerate().take(usize::from(size.rows)) {
        for (c, ch) in text.chars().enumerate().take(cols) {
            cells[r * cols + c].ch = ch;
        }
    }
    Snapshot {
        size,
        cells,
        cursor: Cursor {
            row: 0,
            col: 0,
            visible: true,
            style: CursorStyle::default(),
        },
        modes: TermModes::default(),
    }
}

fn index(g: &Grid, row: u16, col: u16) -> usize {
    usize::from(row) * usize::from(g.size.cols) + usize::from(col)
}

pub(super) fn at(g: &Grid, row: u16, col: u16) -> &Cell {
    &g.cells[index(g, row, col)]
}

fn set(g: &mut Grid, row: u16, col: u16, ch: char) {
    let i = index(g, row, col);
    g.cells[i].ch = ch;
}

pub(super) fn text(g: &Grid, row: u16) -> String {
    (0..g.size.cols).map(|c| at(g, row, c).ch).collect()
}

/// A grid with a wide character at (0, 2) and its spacer at (0, 3).
fn wide_grid() -> Grid {
    let mut g = grid(Size::new(6, 1), &["ab"]);
    g.cells[2].ch = '世';
    g.cells[2].width = CellWidth::Wide;
    g.cells[3].width = CellWidth::WideSpacer;
    g
}

/// Asserts `u` holds exactly the runs `(row, col, len)`, in order, and that
/// each carries the cells of the same span of the NEW grid `new`.
fn assert_runs(u: &FrameUpdate, new: &Grid, expected: &[(u16, u16, usize)]) {
    let got: Vec<_> = u
        .runs
        .iter()
        .map(|r| (r.row, r.col, r.cells.len()))
        .collect();
    assert_eq!(got, expected);
    for r in &u.runs {
        let start = index(new, r.row, r.col);
        assert_eq!(r.cells, new.cells[start..start + r.cells.len()]);
    }
}

/// Changes only the foreground colour of one cell.
fn recolour(g: &mut Grid, row: u16, col: u16) {
    let i = index(g, row, col);
    g.cells[i].fg = Color::Indexed(1);
}

/// Writes a wide character at `col` and its spacer after it.
fn put_wide(g: &mut Grid, row: u16, col: u16) {
    let i = index(g, row, col);
    g.cells[i].ch = '世';
    g.cells[i].width = CellWidth::Wide;
    g.cells[i + 1].width = CellWidth::WideSpacer;
}

#[test]
fn first_frame_is_full() {
    let mut g = grid(Size::new(5, 3), &["hi", "", "yo"]);
    g.modes.bracketed_paste = true;
    let u = diff(None, &g);
    assert!(u.full);
    assert_runs(&u, &g, &[(0, 0, 5), (1, 0, 5), (2, 0, 5)]);
    assert_eq!((u.cursor, u.modes), (g.cursor, g.modes));
}

#[test]
fn size_change_forces_full() {
    let a = grid(Size::new(5, 3), &[]);
    let b = grid(Size::new(6, 3), &[]);
    assert!(diff(Some(&a), &b).full);
}

#[test]
fn identical_grids_send_no_runs() {
    let a = grid(Size::new(5, 3), &["hi"]);
    let mut b = a.clone();
    let u = diff(Some(&a), &b);
    assert!(!u.full);
    assert_runs(&u, &b, &[]);
    assert_eq!(u.cursor, a.cursor);
    // Cursor and modes ride along even when no cell changed.
    b.cursor = Cursor {
        row: 2,
        col: 3,
        visible: false,
        style: CursorStyle::default(),
    };
    b.modes.app_cursor = true;
    let u = diff(Some(&a), &b);
    assert_runs(&u, &b, &[]);
    assert_eq!((u.cursor, u.modes), (b.cursor, b.modes));
}

#[test]
fn changed_span_is_one_run() {
    let a = grid(Size::new(8, 3), &[]);
    let mut b = a.clone();
    for c in 2..5 {
        set(&mut b, 1, c, 'x');
    }
    assert_runs(&diff(Some(&a), &b), &b, &[(1, 2, 3)]);
}

#[test]
fn separate_changes_are_separate_runs() {
    let a = grid(Size::new(8, 1), &[]);
    let mut b = a.clone();
    set(&mut b, 0, 1, 'x');
    set(&mut b, 0, 7, 'y');
    assert_runs(&diff(Some(&a), &b), &b, &[(0, 1, 1), (0, 7, 1)]);
}

#[test]
fn diff_never_splits_wide_char() {
    let a = wide_grid();
    // Only the spacer changes, then only the wide cell.
    for col in [3, 2] {
        let mut b = a.clone();
        recolour(&mut b, 0, col);
        assert_runs(&diff(Some(&a), &b), &b, &[(0, 2, 2)]);
    }
}

#[test]
fn widened_run_merges_with_an_abutting_change() {
    let a = wide_grid();
    let mut b = a.clone();
    set(&mut b, 0, 1, 'x');
    recolour(&mut b, 0, 3);
    // Cell 1 changed itself, 2 is pulled in by the spacer: one run.
    assert_runs(&diff(Some(&a), &b), &b, &[(0, 1, 3)]);
}

#[test]
fn new_wide_over_normal_cells_is_sent_whole() {
    let a = grid(Size::new(6, 1), &["abcdef"]);
    let mut b = a.clone();
    put_wide(&mut b, 0, 2);
    assert_runs(&diff(Some(&a), &b), &b, &[(0, 2, 2)]);
}

#[test]
fn wide_pair_at_the_last_columns_is_sent_whole() {
    // A spacer in column 0 is unreachable: snapshots put every spacer
    // after its Wide and `compose` only crops on the right.
    let mut a = grid(Size::new(6, 1), &[]);
    put_wide(&mut a, 0, 4);
    let mut b = a.clone();
    recolour(&mut b, 0, 5);
    assert_runs(&diff(Some(&a), &b), &b, &[(0, 4, 2)]);
    let mut b = a.clone();
    recolour(&mut b, 0, 4);
    assert_runs(&diff(Some(&a), &b), &b, &[(0, 4, 2)]);
}

#[test]
fn widened_span_does_not_leak_across_rows() {
    let mut a = grid(Size::new(6, 2), &[]);
    put_wide(&mut a, 0, 4);
    let mut b = a.clone();
    recolour(&mut b, 0, 5);
    recolour(&mut b, 1, 0);
    assert_runs(&diff(Some(&a), &b), &b, &[(0, 4, 2), (1, 0, 1)]);
}

/// The cells of `text` in the message row's own style, on a row of `cols`.
fn plain_cells(text: &str, cols: u16) -> Vec<Cell> {
    let span = Span {
        style: MESSAGE_STYLE,
        text: text.into(),
    };
    styled_cells(&[span], cols)
}

fn overlaid(size: Size, text: &str) -> Grid {
    let mut g = grid(size, &["pane", "pane"]);
    overlay_message(&mut g.cells, size, &plain_cells(text, size.cols));
    g
}

#[test]
fn styled_cells_keep_their_styles() {
    let red = BorderStyle {
        fg: Color::Indexed(1),
        ..MESSAGE_STYLE
    };
    let spans = [
        Span {
            style: red,
            text: "ab".into(),
        },
        Span {
            style: MESSAGE_STYLE,
            text: "c".into(),
        },
    ];
    let size = Size::new(5, 1);
    let cells = styled_cells(&spans, size.cols);
    let shape: Vec<_> = cells.iter().map(|c| (c.ch, c.fg, c.attrs)).collect();
    let reverse = Attrs::REVERSE;
    assert_eq!(
        shape,
        [
            ('a', Color::Indexed(1), reverse),
            ('b', Color::Indexed(1), reverse),
            ('c', Color::Default, reverse),
        ]
    );
    let mut g = grid(size, &[]);
    overlay_message(&mut g.cells, size, &cells);
    assert_eq!(text(&g, 0), "abc  ");
    for col in 3..5 {
        let cell = at(&g, 0, col);
        assert_eq!((cell.fg, cell.attrs), (Color::Default, reverse), "{col}");
    }
    assert_eq!(styled_cells(&spans, 1).len(), 1);
}

/// A red style, apart from the message row's own.
const RED: BorderStyle = BorderStyle {
    fg: Color::Indexed(1),
    ..MESSAGE_STYLE
};

/// A span of `text` in `style`.
fn span(style: BorderStyle, text: &str) -> Span {
    Span {
        style,
        text: text.into(),
    }
}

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
fn message_fills_the_bottom_row_in_reverse_video() {
    let g = overlaid(Size::new(8, 2), "hi");
    assert_eq!(text(&g, 0), "pane    ");
    assert_eq!(text(&g, 1), "hi      ");
    for col in 0..8 {
        assert_eq!(at(&g, 1, col).attrs, Attrs::REVERSE, "col {col}");
        assert_eq!(at(&g, 0, col).attrs, Attrs::EMPTY, "col {col}");
    }
}

#[test]
fn message_truncated_to_width() {
    let g = overlaid(Size::new(4, 2), "too long for the row");
    assert_eq!(text(&g, 1), "too ");
}

#[test]
fn message_hides_control_characters() {
    let g = overlaid(Size::new(6, 1), "a\x1b[2Jb\n");
    assert_eq!(text(&g, 0), "a [2Jb");
}

#[test]
fn message_marks_bidi_and_zero_width_characters() {
    let g = overlaid(Size::new(10, 1), "a\u{202e}b\u{200b}c\u{feff}d\u{2066}");
    assert_eq!(text(&g, 0), "a\u{FFFD}b\u{FFFD}c\u{FFFD}d\u{FFFD}  ");
}

#[test]
fn message_on_an_empty_grid_does_nothing() {
    let mut cells = Vec::new();
    overlay_message(&mut cells, Size::new(0, 0), &plain_cells("hi", 0));
    assert_eq!(cells, []);
}

/// The bottom row of `g` as `(char, width)` pairs.
fn row_shape(g: &Grid, row: u16) -> Vec<(char, CellWidth)> {
    (0..g.size.cols)
        .map(|c| (at(g, row, c).ch, at(g, row, c).width))
        .collect()
}

#[test]
fn wide_characters_take_a_wide_cell_and_a_spacer() {
    let g = overlaid(Size::new(6, 1), "漢字");
    assert_eq!(
        row_shape(&g, 0),
        [
            ('漢', CellWidth::Wide),
            (' ', CellWidth::WideSpacer),
            ('字', CellWidth::Wide),
            (' ', CellWidth::WideSpacer),
            (' ', CellWidth::Normal),
            (' ', CellWidth::Normal),
        ]
    );
    assert!((0..6).all(|c| at(&g, 0, c).attrs == Attrs::REVERSE));
}

#[test]
fn wide_character_in_the_last_column_is_blank() {
    let g = overlaid(Size::new(5, 1), "abcd漢");
    assert_eq!(text(&g, 0), "abcd ");
    assert!((0..5).all(|c| at(&g, 0, c).width == CellWidth::Normal));
    let g = overlaid(Size::new(5, 1), "漢字漢字漢字");
    let widths: Vec<_> = row_shape(&g, 0).into_iter().map(|(_, w)| w).collect();
    assert_eq!(
        widths[..4],
        [
            CellWidth::Wide,
            CellWidth::WideSpacer,
            CellWidth::Wide,
            CellWidth::WideSpacer
        ]
    );
    assert_eq!(widths[4], CellWidth::Normal);
}

#[test]
fn combining_marks_stay_on_their_cell() {
    let g = overlaid(Size::new(4, 1), "e\u{301}x");
    assert_eq!(at(&g, 0, 0).ch, 'e');
    assert_eq!(at(&g, 0, 0).zerowidth.as_slice(), ['\u{301}']);
    assert_eq!(at(&g, 0, 1).ch, 'x');
}

#[test]
fn escape_sequences_in_a_message_are_not_interpreted() {
    let g = overlaid(Size::new(12, 2), "a\x1b[31mb\u{9b}2Jc\x7f");
    assert_eq!(text(&g, 1), "a [31mb 2Jc ");
    assert_eq!(at(&g, 1, 0).attrs, Attrs::REVERSE);
    assert_eq!(at(&g, 1, 2).fg, Color::Default);
}

#[test]
fn a_message_with_combining_marks_is_not_cut_short() {
    let cells = line_cells(&"e\u{301}".repeat(5), 5);
    assert_eq!(cells.len(), 5);
    assert!(
        cells
            .iter()
            .all(|c| c.ch == 'e' && c.zerowidth.as_slice() == ['\u{301}'])
    );
}

#[test]
fn a_wide_char_that_would_straddle_the_end_is_left_out() {
    let cells = line_cells("ab中", 3);
    assert_eq!(cells.iter().map(|c| c.ch).collect::<String>(), "ab ");
}
