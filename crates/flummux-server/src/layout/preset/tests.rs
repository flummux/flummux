use super::super::tests::{r, size};
use super::*;
use crate::command::{Axis, LayoutChoice, Preset};
use crate::layout::{Layout, Rect};
use crate::model::PaneId;

const DEFAULT: MainPane = MainPane {
    width: 80,
    height: 24,
};

/// `n` panes, `PaneId(0)` to `PaneId(n - 1)`, in a row in that order, in a
/// window of `cols` by `rows`.
fn panes(n: u32, cols: u16, rows: u16) -> Layout {
    let mut layout = Layout::new(PaneId(0), size(30_000, 24));
    for id in 1..n {
        layout
            .split(PaneId(id - 1), PaneId(id), Axis::LeftRight)
            .unwrap();
    }
    layout.set_size(size(cols, rows));
    layout
}

/// `n` panes split evenly into a tree, in a window of 80 by 24.
fn crowd(n: u32) -> Layout {
    let mut layout = Layout::new(PaneId(0), size(60_000, 60_000));
    for id in 1..n {
        let axis = if id % 2 == 0 {
            Axis::TopBottom
        } else {
            Axis::LeftRight
        };
        layout
            .split(PaneId((id - 1) / 2), PaneId(id), axis)
            .unwrap();
    }
    layout.set_size(size(80, 24));
    layout
}

/// The rectangles of panes 0 to `n - 1` after arranging them.
fn rects_of(preset: Preset, n: u32, cols: u16, rows: u16, main: MainPane) -> Vec<Rect> {
    let mut layout = panes(n, cols, rows);
    layout.arrange(preset, main);
    (0..n)
        .map(|id| layout.rect_of(PaneId(id)).unwrap())
        .collect()
}

fn assert_every_pane_has_a_cell(layout: &Layout, n: usize) {
    let rects = layout.rects();
    assert_eq!(rects.len(), n);
    let whole = layout.whole();
    for (i, (id, rect)) in rects.iter().enumerate() {
        assert!(
            rect.cols >= 1 && rect.rows >= 1,
            "{id} has no cell: {rect:?}"
        );
        assert!(
            rect.right() <= whole.right() && rect.bottom() <= whole.bottom(),
            "{id} leaves the window: {rect:?}"
        );
        for (other_id, other) in &rects[i + 1..] {
            let apart = rect.right() <= other.col
                || other.right() <= rect.col
                || rect.bottom() <= other.row
                || other.bottom() <= rect.row;
            assert!(apart, "{id} and {other_id} overlap: {rect:?} {other:?}");
        }
    }
}

#[test]
fn even_layouts_give_the_remainder_to_the_first_panes() {
    assert_eq!(
        rects_of(Preset::EvenHorizontal, 5, 81, 24, DEFAULT),
        [
            r(0, 0, 16, 24),
            r(17, 0, 16, 24),
            r(34, 0, 15, 24),
            r(50, 0, 15, 24),
            r(66, 0, 15, 24)
        ]
    );
    assert_eq!(
        rects_of(Preset::EvenVertical, 5, 81, 24, DEFAULT),
        [
            r(0, 0, 81, 4),
            r(0, 5, 81, 4),
            r(0, 10, 81, 4),
            r(0, 15, 81, 4),
            r(0, 20, 81, 4)
        ]
    );
}

#[test]
fn main_horizontal_cuts_the_main_pane_to_leave_the_others_a_row() {
    assert_eq!(
        rects_of(Preset::MainHorizontal, 5, 81, 24, DEFAULT),
        [
            r(0, 0, 81, 22),
            r(0, 23, 20, 1),
            r(21, 23, 20, 1),
            r(42, 23, 19, 1),
            r(62, 23, 19, 1)
        ]
    );
    assert_eq!(
        rects_of(Preset::MainHorizontal, 3, 80, 30, DEFAULT),
        [r(0, 0, 80, 24), r(0, 25, 40, 5), r(41, 25, 39, 5)]
    );
    let mirrored = rects_of(Preset::MainHorizontalMirrored, 5, 81, 24, DEFAULT);
    assert_eq!(mirrored[0], r(0, 2, 81, 22));
    assert_eq!(mirrored[1], r(0, 0, 20, 1));
}

#[test]
fn main_vertical_uses_main_pane_width() {
    assert_eq!(
        rects_of(Preset::MainVertical, 5, 81, 24, DEFAULT),
        [
            r(0, 0, 79, 24),
            r(80, 0, 1, 6),
            r(80, 7, 1, 5),
            r(80, 13, 1, 5),
            r(80, 19, 1, 5)
        ]
    );
    let wide = MainPane {
        width: 50,
        height: 24,
    };
    assert_eq!(
        rects_of(Preset::MainVertical, 3, 80, 24, wide),
        [r(0, 0, 50, 24), r(51, 0, 29, 12), r(51, 13, 29, 11)]
    );
    let mirrored = rects_of(Preset::MainVerticalMirrored, 5, 81, 24, DEFAULT);
    assert_eq!(mirrored[0], r(2, 0, 79, 24));
    assert_eq!(mirrored[1], r(0, 0, 1, 6));
}

#[test]
fn main_height_below_the_window_is_used_as_asked() {
    let short = MainPane {
        width: 80,
        height: 10,
    };
    assert_eq!(
        rects_of(Preset::MainHorizontal, 3, 80, 24, short),
        [r(0, 0, 80, 10), r(0, 11, 40, 13), r(41, 11, 39, 13)]
    );
}

#[test]
fn tiled_gives_the_remainder_to_the_last_row_and_column() {
    assert_eq!(
        rects_of(Preset::Tiled, 5, 81, 24, DEFAULT),
        [
            r(0, 0, 40, 7),
            r(41, 0, 40, 7),
            r(0, 8, 40, 7),
            r(41, 8, 40, 7),
            r(0, 16, 81, 8)
        ]
    );
    let seven = rects_of(Preset::Tiled, 7, 82, 25, DEFAULT);
    assert_eq!(
        seven[..3],
        [r(0, 0, 26, 7), r(27, 0, 26, 7), r(54, 0, 28, 7)]
    );
    assert_eq!(seven[6], r(0, 16, 82, 9));
}

#[test]
fn tiled_gives_a_short_last_row_the_column_width_and_its_last_pane_the_rest() {
    let eight = rects_of(Preset::Tiled, 8, 82, 25, DEFAULT);
    assert_eq!(eight[6], r(0, 16, 26, 9));
    assert_eq!(eight[7], r(27, 16, 55, 9));
    assert_eq!(
        rects_of(Preset::Tiled, 3, 80, 24, DEFAULT),
        [r(0, 0, 39, 11), r(40, 0, 40, 11), r(0, 12, 80, 12)]
    );
}

#[test]
fn a_preset_too_big_for_the_window_grows_it() {
    let mut layout = panes(5, 5, 3);
    layout.arrange(Preset::EvenHorizontal, DEFAULT);
    assert_eq!(layout.size(), size(9, 3));
    assert!(layout.rects().iter().all(|(_, rect)| rect.cols == 1));
}

#[test]
fn every_preset_gives_every_pane_a_cell_in_any_window() {
    for preset in Preset::ALL {
        for n in 1..=12 {
            for (cols, rows) in [(1, 1), (3, 3), (80, 24)] {
                let mut layout = panes(n, cols, rows);
                layout.arrange(preset, DEFAULT);
                assert_every_pane_has_a_cell(&layout, n as usize);
            }
        }
    }
}

#[test]
fn forty_panes_fit_in_eighty_columns() {
    for preset in Preset::ALL {
        let mut layout = crowd(40);
        layout.arrange(preset, DEFAULT);
        assert_every_pane_has_a_cell(&layout, 40);
    }
    let mut layout = crowd(40);
    layout.arrange(Preset::EvenHorizontal, DEFAULT);
    assert_eq!(layout.size(), size(80, 24));
}

#[test]
fn a_preset_survives_a_resize_round_trip() {
    let mut layout = panes(7, 82, 25);
    layout.arrange(Preset::Tiled, DEFAULT);
    let before = layout.rects();
    layout.set_size(size(20, 6));
    assert_every_pane_has_a_cell(&layout, 7);
    layout.set_size(size(82, 25));
    assert_eq!(layout.rects(), before);
}

#[test]
fn next_and_previous_start_at_the_ends() {
    let mut layout = panes(3, 80, 24);
    layout.select(LayoutChoice::Next, DEFAULT);
    assert_eq!(layout.last_preset(), Some(Preset::EvenHorizontal));

    let mut layout = panes(3, 80, 24);
    layout.select(LayoutChoice::Previous, DEFAULT);
    assert_eq!(layout.last_preset(), Some(Preset::Tiled));
    layout.select(LayoutChoice::Next, DEFAULT);
    assert_eq!(layout.last_preset(), Some(Preset::EvenHorizontal));

    let mut layout = panes(3, 80, 24);
    let before = layout.rects();
    layout.select(LayoutChoice::Reapply, DEFAULT);
    assert_eq!(layout.rects(), before);
    assert_eq!(layout.last_preset(), None);
}

#[test]
fn reapply_arranges_the_last_preset_again() {
    let mut layout = panes(4, 81, 24);
    layout.select(LayoutChoice::Preset(Preset::Tiled), DEFAULT);
    let tiled = layout.rects();
    layout.set_size(size(120, 40));
    layout.select(LayoutChoice::Reapply, DEFAULT);
    assert_ne!(layout.rects(), tiled);
    assert_eq!(layout.rects(), {
        let mut fresh = panes(4, 120, 40);
        fresh.arrange(Preset::Tiled, DEFAULT);
        fresh.rects()
    });
}

#[test]
fn presets_keep_pane_order_and_one_pane_is_left_alone() {
    let order: Vec<PaneId> = (0..5).map(PaneId).collect();
    for preset in Preset::ALL {
        let mut layout = panes(5, 81, 24);
        layout.arrange(preset, DEFAULT);
        let mirrored = matches!(
            preset,
            Preset::MainHorizontalMirrored | Preset::MainVerticalMirrored
        );
        let mut expected = order.clone();
        if mirrored {
            expected.rotate_left(1);
        }
        assert_eq!(layout.panes(), expected, "{preset}");
    }
    let mut alone = panes(1, 80, 24);
    let before = alone.rects();
    alone.select(LayoutChoice::Preset(Preset::Tiled), DEFAULT);
    assert_eq!(alone.rects(), before);
    assert_eq!(alone.last_preset(), None);
}

#[test]
fn a_mirrored_layout_keeps_its_main_pane_through_the_cycle() {
    let mut layout = panes(4, 81, 24);
    for _ in 0..2 {
        for preset in Preset::ALL {
            layout.select(LayoutChoice::Preset(preset), DEFAULT);
            let main = layout.rect_of(PaneId(0)).unwrap();
            let biggest = layout
                .rects()
                .iter()
                .map(|(_, rect)| rect.cols * rect.rows)
                .max();
            if matches!(
                preset,
                Preset::MainHorizontal
                    | Preset::MainHorizontalMirrored
                    | Preset::MainVertical
                    | Preset::MainVerticalMirrored
            ) {
                assert_eq!(Some(main.cols * main.rows), biggest, "{preset}");
            }
        }
    }
    layout.select(LayoutChoice::Preset(Preset::EvenHorizontal), DEFAULT);
    assert_eq!(layout.panes(), (0..4).map(PaneId).collect::<Vec<_>>());
}

#[test]
fn the_last_preset_survives_splits_and_removals() {
    let mut layout = panes(3, 80, 24);
    layout.arrange(Preset::MainVertical, DEFAULT);
    layout.split(PaneId(1), PaneId(9), Axis::TopBottom).unwrap();
    assert_eq!(layout.last_preset(), Some(Preset::MainVertical));
    layout.remove(PaneId(2));
    layout.set_size(size(100, 30));
    assert_eq!(layout.last_preset(), Some(Preset::MainVertical));
}
