use flummux_protocol::Size;

use super::*;
use crate::command::Axis;
use crate::model::PaneId;

pub(super) const P0: PaneId = PaneId(0);
pub(super) const P1: PaneId = PaneId(1);
pub(super) const P2: PaneId = PaneId(2);

pub(super) fn r(col: u16, row: u16, cols: u16, rows: u16) -> Rect {
    Rect {
        col,
        row,
        cols,
        rows,
    }
}

pub(super) fn size(cols: u16, rows: u16) -> Size {
    Size { cols, rows }
}

pub(super) fn two(axis: Axis) -> Layout {
    let mut layout = Layout::new(P0, size(80, 24));
    layout.split(P0, P1, axis).unwrap();
    layout
}

pub(super) fn three() -> Layout {
    let mut layout = two(Axis::LeftRight);
    layout.split(P1, P2, Axis::TopBottom).unwrap();
    layout
}

#[test]
fn new_layout_is_one_pane_filling_the_window() {
    let layout = Layout::new(P0, size(80, 24));
    assert_eq!(layout.rects(), [(P0, r(0, 0, 80, 24))]);
    assert_eq!(layout.separators(), []);
}

#[test]
fn split_left_right_gives_original_the_larger_half() {
    let layout = two(Axis::LeftRight);
    assert_eq!(
        layout.rects(),
        [(P0, r(0, 0, 40, 24)), (P1, r(41, 0, 39, 24))]
    );
    assert_eq!(
        layout.separators(),
        [Separator {
            rect: r(40, 0, 1, 24),
            axis: Axis::LeftRight
        }]
    );
}

#[test]
fn split_top_bottom() {
    let layout = two(Axis::TopBottom);
    assert_eq!(
        layout.rects(),
        [(P0, r(0, 0, 80, 12)), (P1, r(0, 13, 80, 11))]
    );
    assert_eq!(
        layout.separators(),
        [Separator {
            rect: r(0, 12, 80, 1),
            axis: Axis::TopBottom
        }]
    );
}

#[test]
fn nested_split_only_divides_the_target() {
    let layout = three();
    assert_eq!(
        layout.rects(),
        [
            (P0, r(0, 0, 40, 24)),
            (P1, r(41, 0, 39, 12)),
            (P2, r(41, 13, 39, 11))
        ]
    );
    assert_eq!(
        layout.separators(),
        [
            Separator {
                rect: r(40, 0, 1, 24),
                axis: Axis::LeftRight
            },
            Separator {
                rect: r(41, 12, 39, 1),
                axis: Axis::TopBottom
            },
        ]
    );
}

#[test]
fn split_refuses_below_minimum() {
    let mut layout = Layout::new(P0, size(2, 24));
    let before = layout.clone();
    assert_eq!(
        layout.split(P0, P1, Axis::LeftRight),
        Err(LayoutError::TooSmall(P0))
    );
    assert_eq!(layout, before);

    let mut layout = Layout::new(P0, size(3, 24));
    layout.split(P0, P1, Axis::LeftRight).unwrap();
    assert_eq!(layout.rects(), [(P0, r(0, 0, 1, 24)), (P1, r(2, 0, 1, 24))]);
    assert!(matches!(
        layout.split(P0, P2, Axis::LeftRight),
        Err(LayoutError::TooSmall(_))
    ));
    assert!(matches!(
        layout.split(P1, P2, Axis::LeftRight),
        Err(LayoutError::TooSmall(_))
    ));
    layout.split(P1, P2, Axis::TopBottom).unwrap();
}

#[test]
fn split_unknown_pane_errors() {
    let mut layout = Layout::new(P0, size(80, 24));
    assert_eq!(
        layout.split(PaneId(9), P1, Axis::LeftRight),
        Err(LayoutError::PaneNotFound(PaneId(9)))
    );
}

#[test]
fn resize_scales_proportionally_and_restores() {
    let mut layout = two(Axis::LeftRight);
    layout.set_size(size(40, 24));
    assert_eq!(layout.rect_of(P0).unwrap().cols, 20);
    assert_eq!(layout.rect_of(P1).unwrap().cols, 19);
    layout.set_size(size(80, 24));
    assert_eq!(layout.rect_of(P0).unwrap().cols, 40);
    assert_eq!(layout.rect_of(P1).unwrap().cols, 39);
}

#[test]
fn set_size_never_goes_below_min() {
    let mut layout = Layout::new(P0, size(7, 1));
    layout.split(P0, P1, Axis::LeftRight).unwrap();
    layout.split(P0, P2, Axis::LeftRight).unwrap();
    layout.split(P1, PaneId(3), Axis::LeftRight).unwrap();
    assert_eq!(layout.panes().len(), 4);
    layout.set_size(size(2, 1));
    assert_eq!(layout.size(), size(7, 1));
    assert!(layout.rects().iter().all(|(_, rect)| rect.cols == 1));
}

#[test]
fn remove_gives_space_to_sibling() {
    let mut layout = two(Axis::LeftRight);
    assert_eq!(layout.remove(P1), Removal::Removed);
    assert_eq!(layout.rects(), [(P0, r(0, 0, 80, 24))]);

    let mut layout = three();
    assert_eq!(layout.remove(P1), Removal::Removed);
    assert_eq!(layout.rect_of(P2), Some(r(41, 0, 39, 24)));
    assert_eq!(layout.remove(P0), Removal::Removed);
    assert_eq!(layout.rects(), [(P2, r(0, 0, 80, 24))]);
}

#[test]
fn remove_last_and_unknown() {
    let mut layout = Layout::new(P0, size(80, 24));
    assert_eq!(layout.remove(P0), Removal::Last);
    assert_eq!(layout.rects(), [(P0, r(0, 0, 80, 24))]);
    assert_eq!(layout.remove(PaneId(9)), Removal::NotFound);
}

/// Asserts that each cell of the window is one pane's or one separator's.
pub(super) fn assert_exact_cover(layout: &Layout) {
    let Size { cols, rows } = layout.size();
    let mut seen = vec![0u8; usize::from(cols) * usize::from(rows)];
    let rects = layout
        .rects()
        .into_iter()
        .map(|(_, rect)| rect)
        .chain(layout.separators().into_iter().map(|s| s.rect));
    for rect in rects {
        assert!(rect.cols >= 1 && rect.rows >= 1, "{rect:?}");
        assert!(rect.right() <= cols && rect.bottom() <= rows, "{rect:?}");
        for row in rect.row..rect.bottom() {
            for col in rect.col..rect.right() {
                assert!(rect.contains(col, row));
                seen[usize::from(row) * usize::from(cols) + usize::from(col)] += 1;
            }
        }
    }
    assert!(seen.iter().all(|&n| n == 1), "{layout:?}");
}

#[test]
fn every_cell_is_a_pane_or_a_separator() {
    for cols in 1..=12 {
        for rows in 1..=12 {
            for first in [Axis::LeftRight, Axis::TopBottom] {
                for splits in 0..=4u32 {
                    let mut layout = Layout::new(P0, size(cols, rows));
                    let mut last = P0;
                    let mut axis = first;
                    for id in 1..=splits {
                        let new = PaneId(id);
                        if layout.split(last, new, axis).is_ok() {
                            last = new;
                        }
                        axis = match axis {
                            Axis::LeftRight => Axis::TopBottom,
                            Axis::TopBottom => Axis::LeftRight,
                        };
                    }
                    assert_exact_cover(&layout);
                }
            }
        }
    }
}

#[test]
fn grown_stops_at_zero_and_at_the_largest_coordinate() {
    assert_eq!(r(5, 6, 3, 2).grown(2), r(3, 4, 7, 6));
    assert_eq!(r(1, 0, 3, 2).grown(2), r(0, 0, 6, 4));
    let far = r(u16::MAX - 3, u16::MAX - 1, 2, 1);
    assert_eq!(far.grown(4), r(u16::MAX - 7, u16::MAX - 5, 7, 5));
    assert_eq!(
        r(0, 0, u16::MAX, u16::MAX).grown(1),
        r(0, 0, u16::MAX, u16::MAX)
    );
}
