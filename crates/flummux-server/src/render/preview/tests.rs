//! Tests of drawing a tree's preview.

use flummux_config::BorderLines;
use flummux_protocol::Color;

use super::*;
use crate::floating::tree::preview::strip;
use crate::screen::new_screen;

const BLUE: Color = Color::Indexed(4);
const RED: Color = Color::Indexed(1);
const PICKER: PickerOptions = PickerOptions {
    time: None,
    colour: BLUE,
    active: RED,
};

/// A screen of `size` after `bytes`.
fn screen(size: Size, bytes: &[u8]) -> Box<dyn Screen> {
    let mut screen = new_screen(size, 10);
    screen.feed(bytes);
    screen
}

/// A preview of `size` of one pane without a label.
fn alone(screen: &dyn Screen, size: Size) -> Vec<Vec<Cell>> {
    let column = Column {
        screen,
        label: None,
        active: true,
    };
    let strip = strip(1, 0, 0, size.cols);
    preview_rows(size, &strip, &[column], &Look::default(), PICKER)
}

/// A preview of `size` laid out by `strip`, of blank panes labelled
/// `labels`, the first of them active.
fn labelled(size: Size, strip: &Strip, labels: &[&str]) -> Vec<Vec<Cell>> {
    let blank = screen(Size::new(10, 5), b"\x1b[?25l");
    let columns: Vec<Column<'_>> = labels
        .iter()
        .enumerate()
        .map(|(at, label)| Column {
            screen: blank.as_ref(),
            label: Some((*label).to_owned()),
            active: at == 0,
        })
        .collect();
    preview_rows(size, strip, &columns, &Look::default(), PICKER)
}

fn text(row: &[Cell]) -> String {
    row.iter().map(|cell| cell.ch).collect()
}

/// The characters in column `col` of `rows`, from the top.
fn down(rows: &[Vec<Cell>], col: usize) -> String {
    rows.iter().map(|row| row[col].ch).collect()
}

/// The columns of `row` whose cells are in reverse.
fn reversed(row: &[Cell]) -> Vec<usize> {
    (0..row.len())
        .filter(|&col| row[col].attrs.contains(Attrs::REVERSE))
        .collect()
}

/// Asserts that no row holds half of a wide character.
fn assert_whole(rows: &[Vec<Cell>]) {
    for row in rows {
        for (col, cell) in row.iter().enumerate() {
            let next = row.get(col + 1).map(|cell| cell.width);
            let wide = cell.width == CellWidth::Wide;
            assert_eq!(wide, next == Some(CellWidth::WideSpacer), "col {col}");
        }
        assert_ne!(row[0].width, CellWidth::WideSpacer);
    }
}

#[test]
fn a_pane_is_cut_around_its_cursor() {
    let pane = Size::new(80, 24);
    let view = Size::new(23, 6);
    for (cursor, first) in [
        (Some((50, 10)), (43, 8)),
        (Some((79, 23)), (57, 18)),
        (Some((3, 1)), (0, 0)),
        (None, (0, 0)),
    ] {
        assert_eq!(crop(pane, cursor, view), first, "{cursor:?}");
    }
    for cursor in [(0, 0), (9, 2), (5, 1)] {
        assert_eq!(crop(Size::new(10, 3), Some(cursor), view), (0, 0));
    }
}

#[test]
fn space_past_a_small_pane_is_blank() {
    let pane = screen(Size::new(10, 2), b"\x1b[?25labcdefghijklm");
    let rows = alone(pane.as_ref(), Size::new(36, 5));
    assert_eq!(rows.len(), 5);
    assert_eq!(text(&rows[0][..10]), "abcdefghij");
    assert_eq!(text(&rows[1][..3]), "klm");
    let blank = vec![Cell::blank(); 36];
    assert_eq!(rows[0][10..], blank[10..]);
    assert_eq!(rows[1][3..], blank[3..]);
    assert_eq!(rows[2..], vec![blank; 3]);
}

#[test]
fn a_wide_short_pane_is_blank_below() {
    let digits = "0123456789".repeat(16);
    let pane = screen(Size::new(80, 2), format!("{digits}\x1b[1;51H").as_bytes());
    let rows = alone(pane.as_ref(), Size::new(23, 6));
    for row in &rows[..2] {
        assert_eq!(text(row), "34567890123456789012345");
    }
    assert_eq!(reversed(&rows[0]), [7]);
    assert_eq!(rows[2..], vec![vec![Cell::blank(); 23]; 4]);
}

#[test]
fn colours_and_attributes_are_kept() {
    let pane = screen(Size::new(10, 2), "\x1b[1;31;44mxe\u{301}".as_bytes());
    let rows = alone(pane.as_ref(), Size::new(36, 5));
    assert_eq!(rows[0][..2], pane.live_row(0)[..2]);
    let x = &rows[0][0];
    assert_eq!((x.ch, x.fg, x.bg), ('x', RED, BLUE));
    assert!(x.attrs.contains(Attrs::BOLD));
}

#[test]
fn the_cursor_is_reverse_and_a_hidden_one_is_not_drawn() {
    let size = Size::new(36, 5);
    let mut pane = screen(Size::new(10, 2), "a中\x1b[1;1H".as_bytes());
    assert_eq!(reversed(&alone(pane.as_ref(), size)[0]), [0]);
    pane.feed(b"\x1b[1;2H");
    assert_eq!(reversed(&alone(pane.as_ref(), size)[0]), [1, 2]);
    pane.feed(b"\x1b[1;3H");
    assert_eq!(reversed(&alone(pane.as_ref(), size)[0]), [1, 2]);
    pane.feed(b"\x1b[?25l");
    assert_eq!(
        reversed(&alone(pane.as_ref(), size)[0]),
        Vec::<usize>::new()
    );
}

#[test]
fn a_cut_wide_character_leaves_a_blank() {
    let line = format!("{}\x1b[1;11H", "中".repeat(20));
    let pane = screen(Size::new(40, 1), line.as_bytes());
    let rows = alone(pane.as_ref(), Size::new(10, 1));
    assert_eq!(rows[0][0], Cell::blank());
    assert_eq!(rows[0][9], Cell::blank());
    assert_eq!(rows[0].iter().filter(|cell| cell.ch == '中').count(), 4);
    assert_whole(&rows);

    let narrow = screen(Size::new(1, 2), "中\x1b[2;1H".as_bytes());
    let rows = alone(narrow.as_ref(), Size::new(36, 5));
    assert_eq!(text(&rows[0][..2]), "? ");
    assert_whole(&rows);
}

#[test]
fn columns_are_parted_and_labelled() {
    let size = Size::new(76, 10);
    let rows = labelled(size, &strip(2, 0, 0, 76), &["0:vim", "1"]);
    assert_eq!(down(&rows, 37), "│".repeat(10));
    assert_eq!(rows[0][37].fg, Look::default().active_border.fg);
    assert_eq!(text(&rows[4][14..23]), "╭───────╮");
    assert_eq!(text(&rows[5][14..23]), "│ 0:vim │");
    assert_eq!(text(&rows[6][14..23]), "╰───────╯");
    assert!(rows[5][16..21].iter().all(|cell| cell.fg == RED));
    assert_eq!(rows[5][14].fg, Look::default().active_border.fg);
    let one = rows[5].iter().find(|cell| cell.ch == '1').unwrap();
    assert_eq!((one.fg, one.bg), (BLUE, Color::Default));
    assert_eq!(text(&rows[3]).trim_matches([' ', '│']), "");
}

#[test]
fn arrows_show_half_way_down() {
    let rows = labelled(Size::new(76, 10), &strip(7, 0, 3, 76), &["3", "4", "5"]);
    assert_eq!(down(&rows, 0), "     <    ");
    assert_eq!(down(&rows, 75), "     >    ");
    for col in [2, 25, 48, 73] {
        assert_eq!(down(&rows, col), "│".repeat(10), "col {col}");
    }
}

#[test]
fn simple_lines_part_the_columns_in_ascii() {
    let pane = screen(Size::new(10, 5), b"\x1b[?25l");
    let column = || Column {
        screen: pane.as_ref(),
        label: None,
        active: false,
    };
    let look = Look {
        lines: BorderLines::Simple,
        ..Look::default()
    };
    let size = Size::new(76, 6);
    let columns = [column(), column()];
    let rows = preview_rows(size, &strip(2, 0, 0, 76), &columns, &look, PICKER);
    assert_eq!(down(&rows, 37), "||||||");
}

#[test]
fn a_label_is_cut_to_the_column() {
    let size = Size::new(72, 6);
    let long = "中".repeat(40);
    let rows = labelled(size, &strip(3, 0, 0, 72), &[&long, "a\tb", "c"]);
    assert_whole(&rows);
    assert_eq!(down(&rows, 23), "│".repeat(6));
    let label = &rows[3][..23];
    assert_eq!(label.iter().filter(|cell| cell.ch == '中').count(), 9);
    assert_eq!(text(&label[..4]), " │ 中");
    assert_eq!((label[21].ch, label[22].ch), (' ', '│'));
    assert!(text(&rows[3][24..47]).contains("│ a b │"));
}

#[test]
fn a_pane_alone_has_no_label() {
    let pane = screen(Size::new(10, 5), b"\x1b[?25l");
    let rows = alone(pane.as_ref(), Size::new(36, 6));
    assert_eq!(rows, vec![vec![Cell::blank(); 36]; 6]);
}
