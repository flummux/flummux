//! Tests of the preview's sizes and columns.

use std::slice;

use super::*;

/// The rows of the list and of the preview for a box of 80 columns whose
/// body has `rows` rows.
fn rows_of(preview: Preview, lines: usize, rows: u16) -> (usize, Option<u16>) {
    let split = split(preview, lines, Size::new(76, rows));
    (split.list, split.preview.map(|size| size.rows))
}

/// Both sizes of a preview, on every body of 19 to 100 rows, under 1 to 60
/// lines.
fn every_case() -> impl Iterator<Item = (Preview, u16, usize)> {
    [Preview::Normal, Preview::Big]
        .into_iter()
        .flat_map(|preview| (19..=100).map(move |rows| (preview, rows)))
        .flat_map(|(preview, rows)| (1..=60).map(move |lines| (preview, rows, lines)))
}

#[test]
fn the_sizes_are_tmux_s() {
    assert_eq!(rows_of(Preview::Normal, 3, 21), (11, Some(9)));
    assert_eq!(rows_of(Preview::Normal, 13, 21), (11, Some(9)));
    assert_eq!(rows_of(Preview::Normal, 14, 21), (14, Some(6)));
    assert_eq!(rows_of(Preview::Normal, 100, 21), (14, Some(6)));
    assert_eq!(rows_of(Preview::Big, 100, 21), (5, Some(15)));
    assert_eq!(rows_of(Preview::Big, 3, 21), (3, Some(17)));
    assert_eq!(rows_of(Preview::Big, 1, 21), (2, Some(18)));
    assert_eq!(rows_of(Preview::Off, 3, 21), (21, None));
}

#[test]
fn a_box_under_40_by_21_has_no_preview() {
    for preview in [Preview::Normal, Preview::Big] {
        let shows = |cols, rows| split(preview, 100, Size::new(cols, rows)).preview.is_some();
        assert!(shows(36, 19));
        assert!(!shows(35, 19) && !shows(200, 18) && !shows(35, 100));
    }
    assert_eq!(rows_of(Preview::Normal, 100, 18), (18, None));
}

#[test]
fn every_split_fills_the_body() {
    for (preview, rows, lines) in every_case() {
        let split = split(preview, lines, Size::new(76, rows));
        let shown = split.preview.unwrap();
        assert_eq!(split.list + 1 + usize::from(shown.rows), usize::from(rows));
        assert!(shown.rows >= 5 && split.list >= 2 && shown.cols == 76);
    }
}

/// Whether items are left out on the left and on the right.
fn arrows(strip: &Strip) -> (bool, bool) {
    (strip.left, strip.right)
}

#[test]
fn items_that_fit_share_the_width() {
    let strip = strip(2, 0, 0, 76);
    assert_eq!(strip.items, 0..2);
    assert_eq!(arrows(&strip), (false, false));
    assert_eq!(strip.columns, [0..37, 38..76]);
}

#[test]
fn one_item_takes_it_all() {
    let strip = strip(1, 0, 0, 76);
    assert_eq!(strip.items, 0..1);
    assert_eq!(strip.columns, slice::from_ref(&(0..76)));
}

#[test]
fn an_arrow_marks_items_left_out() {
    let strip = strip(7, 0, 0, 76);
    assert_eq!(strip.items, 0..3);
    assert_eq!(arrows(&strip), (false, true));
    assert_eq!(strip.columns, [0..23, 24..47, 48..73]);
}

#[test]
fn both_arrows_show_in_the_middle() {
    let strip = strip(7, 0, 3, 76);
    assert_eq!(strip.items, 3..6);
    assert_eq!(arrows(&strip), (true, true));
    assert_eq!(strip.columns, [3..25, 26..48, 49..73]);
}

#[test]
fn the_active_item_is_in_view() {
    assert_eq!(strip(10, 5, 0, 76).items, 4..7);
    assert_eq!(strip(10, 8, 0, 76).items, 7..10);
}

#[test]
fn a_shift_stops_at_the_ends() {
    let last = strip(7, 0, 99, 76);
    assert_eq!((last.shift, last.items), (4, 4..7));
    let first = strip(7, 0, -99, 76);
    assert_eq!((first.shift, first.items), (0, 0..3));
    assert_eq!(strip(10, 5, -99, 76).shift, -4);
}

#[test]
fn a_narrow_preview_shows_one() {
    let strip = strip(3, 1, 0, 36);
    assert_eq!(strip.items, 1..2);
    assert_eq!(arrows(&strip), (true, true));
    assert_eq!(strip.columns, slice::from_ref(&(3..33)));
}

#[test]
fn no_items_have_no_columns() {
    let strip = strip(0, 0, 0, 76);
    assert_eq!(strip.items, 0..0);
    assert_eq!(strip.columns, Vec::<Range<u16>>::new());
}
