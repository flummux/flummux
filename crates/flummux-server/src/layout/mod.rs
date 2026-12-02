//! The pane layout of a window: a binary tree of splits and its geometry.

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used by select-pane and resize-pane")
)]
mod navigate;

use std::mem;

use flummux_protocol::Size;

use crate::command::Axis;
use crate::model::PaneId;

/// Cells a separator occupies along its split's axis.
const SEPARATOR: u16 = 1;
/// The smallest extent of a pane in either dimension.
const MIN_PANE: u16 = 1;

/// A rectangle of cells within a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Rect {
    /// Leftmost column.
    pub(crate) col: u16,
    /// Topmost row.
    pub(crate) row: u16,
    /// Width in columns.
    pub(crate) cols: u16,
    /// Height in rows.
    pub(crate) rows: u16,
}

impl Rect {
    /// The rectangle's dimensions.
    pub(crate) fn size(self) -> Size {
        Size {
            cols: self.cols,
            rows: self.rows,
        }
    }

    /// The part of this rectangle `len` cells long along `axis`, starting
    /// `offset` cells in.
    fn span(self, axis: Axis, offset: u16, len: u16) -> Self {
        match axis {
            Axis::LeftRight => Self {
                col: self.col + offset,
                cols: len,
                ..self
            },
            Axis::TopBottom => Self {
                row: self.row + offset,
                rows: len,
                ..self
            },
        }
    }

    /// The column just past the right edge.
    pub(crate) fn right(self) -> u16 {
        self.col + self.cols
    }

    /// The row just past the bottom edge.
    pub(crate) fn bottom(self) -> u16 {
        self.row + self.rows
    }

    /// Whether the cell at `col`, `row` lies inside.
    pub(crate) fn contains(self, col: u16, row: u16) -> bool {
        (self.col..self.right()).contains(&col) && (self.row..self.bottom()).contains(&row)
    }
}

/// The line between the two halves of a split.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Separator {
    /// The cells it occupies.
    pub(crate) rect: Rect,
    /// The axis of the split it divides.
    pub(crate) axis: Axis,
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used by split-window and pane exit")
)]
/// Why a layout change was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum LayoutError {
    /// The pane is not in this layout.
    #[error("can't find pane: {0}")]
    PaneNotFound(PaneId),
    /// The pane has too few cells to split.
    #[error("pane too small: {0}")]
    TooSmall(PaneId),
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used by split-window and pane exit")
)]
/// The result of [`Layout::remove`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Removal {
    /// The pane was removed and its sibling took its space.
    Removed,
    /// The pane is the only one, so nothing changed.
    Last,
    /// The pane is not in this layout.
    NotFound,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Node {
    Pane(PaneId),
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "used by split-window and pane exit")
    )]
    Split {
        axis: Axis,
        first_cells: u16,
        reference: u16,
        first: Box<Node>,
        second: Box<Node>,
    },
}

/// The arrangement of panes in one window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Layout {
    requested: Size,
    root: Node,
}

fn extent(size: Size, axis: Axis) -> u16 {
    match axis {
        Axis::LeftRight => size.cols,
        Axis::TopBottom => size.rows,
    }
}

/// The room a split has to place its separator.
#[derive(Debug, Clone, Copy)]
struct Bounds {
    /// Cells along the axis, less the separator.
    avail: u16,
    min_first: u16,
    min_second: u16,
}

impl Bounds {
    /// `first` cells for the first child, kept within what both children need.
    fn clamp(self, first: u32) -> u16 {
        let most = self.avail - self.min_second;
        u16::try_from(first)
            .map_or(most, |first| first.min(most))
            .max(self.min_first)
    }
}

/// A split laid out within a rectangle.
struct Division<'a> {
    axis: Axis,
    first: &'a Node,
    second: &'a Node,
    #[cfg_attr(not(test), expect(dead_code, reason = "used by resize-pane"))]
    bounds: Bounds,
    #[cfg_attr(not(test), expect(dead_code, reason = "used by resize-pane"))]
    first_len: u16,
    /// The first child, the separator and the second child.
    rects: [Rect; 3],
}

impl Node {
    fn min_size(&self) -> Size {
        match self {
            Self::Pane(_) => Size {
                cols: MIN_PANE,
                rows: MIN_PANE,
            },
            Self::Split {
                axis,
                first,
                second,
                ..
            } => {
                let (a, b) = (first.min_size(), second.min_size());
                match axis {
                    Axis::LeftRight => Size {
                        cols: a.cols + SEPARATOR + b.cols,
                        rows: a.rows.max(b.rows),
                    },
                    Axis::TopBottom => Size {
                        cols: a.cols.max(b.cols),
                        rows: a.rows + SEPARATOR + b.rows,
                    },
                }
            }
        }
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "used by split-window and pane exit")
    )]
    fn contains(&self, pane: PaneId) -> bool {
        match self {
            Self::Pane(id) => *id == pane,
            Self::Split { first, second, .. } => first.contains(pane) || second.contains(pane),
        }
    }

    fn place(&self, rect: Rect, panes: &mut Vec<(PaneId, Rect)>, seps: &mut Vec<Separator>) {
        let Some(div) = self.divide(rect) else {
            if let Self::Pane(id) = self {
                panes.push((*id, rect));
            }
            return;
        };
        let [a, sep, b] = div.rects;
        div.first.place(a, panes, seps);
        seps.push(Separator {
            rect: sep,
            axis: div.axis,
        });
        div.second.place(b, panes, seps);
    }

    /// Where a split divides `rect`, or `None` for a pane.
    fn divide(&self, rect: Rect) -> Option<Division<'_>> {
        let Self::Split {
            axis,
            first_cells,
            reference,
            first,
            second,
        } = self
        else {
            return None;
        };
        let bounds = Bounds {
            avail: extent(rect.size(), *axis) - SEPARATOR,
            min_first: extent(first.min_size(), *axis),
            min_second: extent(second.min_size(), *axis),
        };
        let scaled = (u32::from(*first_cells) * u32::from(bounds.avail) * 2
            + u32::from(*reference))
            / (u32::from(*reference) * 2);
        let first_len = bounds.clamp(scaled);
        let second_len = bounds.avail - first_len;
        Some(Division {
            axis: *axis,
            first,
            second,
            bounds,
            first_len,
            rects: [
                rect.span(*axis, 0, first_len),
                rect.span(*axis, first_len, SEPARATOR),
                rect.span(*axis, first_len + SEPARATOR, second_len),
            ],
        })
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "used by split-window and pane exit")
    )]
    fn split(&mut self, target: PaneId, new: PaneId, axis: Axis, cells: u16) -> bool {
        match self {
            Self::Pane(id) if *id == target => {
                let reference = cells - SEPARATOR;
                *self = Self::Split {
                    axis,
                    first_cells: reference.div_ceil(2),
                    reference,
                    first: Box::new(Self::Pane(target)),
                    second: Box::new(Self::Pane(new)),
                };
                true
            }
            Self::Pane(_) => false,
            Self::Split { first, second, .. } => {
                first.split(target, new, axis, cells) || second.split(target, new, axis, cells)
            }
        }
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "used by split-window and pane exit")
    )]
    fn remove(&mut self, pane: PaneId) -> bool {
        let Self::Split { first, second, .. } = self else {
            return false;
        };
        if matches!(**first, Self::Pane(id) if id == pane) {
            let sibling = mem::replace(&mut **second, Self::Pane(pane));
            *self = sibling;
            true
        } else if matches!(**second, Self::Pane(id) if id == pane) {
            let sibling = mem::replace(&mut **first, Self::Pane(pane));
            *self = sibling;
            true
        } else {
            first.remove(pane) || second.remove(pane)
        }
    }
}

impl Layout {
    /// A layout of one pane filling a window of `size`.
    pub(crate) fn new(pane: PaneId, size: Size) -> Self {
        Self {
            requested: size,
            root: Node::Pane(pane),
        }
    }

    /// The window size in use: the requested size, raised to the minimum.
    pub(crate) fn size(&self) -> Size {
        let min = self.min_size();
        Size {
            cols: self.requested.cols.max(min.cols),
            rows: self.requested.rows.max(min.rows),
        }
    }

    /// Asks for the window to be `size`; [`Self::size`] reports what applies.
    pub(crate) fn set_size(&mut self, size: Size) {
        self.requested = size;
    }

    /// The smallest window that fits every pane and separator.
    pub(crate) fn min_size(&self) -> Size {
        self.root.min_size()
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "used by split-window and pane exit")
    )]
    /// Splits `target`, putting `new` right of or below it.
    pub(crate) fn split(
        &mut self,
        target: PaneId,
        new: PaneId,
        axis: Axis,
    ) -> Result<(), LayoutError> {
        let rect = self
            .rect_of(target)
            .ok_or(LayoutError::PaneNotFound(target))?;
        let cells = extent(rect.size(), axis);
        if cells < MIN_PANE + SEPARATOR + MIN_PANE {
            return Err(LayoutError::TooSmall(target));
        }
        self.root.split(target, new, axis, cells);
        Ok(())
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "used by split-window and pane exit")
    )]
    /// Removes `pane`, giving its space to its sibling.
    pub(crate) fn remove(&mut self, pane: PaneId) -> Removal {
        match &self.root {
            Node::Pane(id) if *id == pane => Removal::Last,
            root if !root.contains(pane) => Removal::NotFound,
            _ => {
                self.root.remove(pane);
                Removal::Removed
            }
        }
    }

    fn place(&self) -> (Vec<(PaneId, Rect)>, Vec<Separator>) {
        let (mut panes, mut seps) = (Vec::new(), Vec::new());
        self.root.place(self.whole(), &mut panes, &mut seps);
        (panes, seps)
    }

    fn whole(&self) -> Rect {
        let Size { cols, rows } = self.size();
        Rect {
            col: 0,
            row: 0,
            cols,
            rows,
        }
    }

    /// Every pane's rectangle, in tree order.
    pub(crate) fn rects(&self) -> Vec<(PaneId, Rect)> {
        self.place().0
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "used by split-window and pane exit")
    )]
    /// The rectangle of `pane`, if it is in the layout.
    pub(crate) fn rect_of(&self, pane: PaneId) -> Option<Rect> {
        self.rects()
            .into_iter()
            .find_map(|(id, rect)| (id == pane).then_some(rect))
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "used by split-window and pane exit")
    )]
    /// Every pane, in tree order.
    pub(crate) fn panes(&self) -> Vec<PaneId> {
        self.rects().into_iter().map(|(id, _)| id).collect()
    }

    /// Every separator, in tree order.
    pub(crate) fn separators(&self) -> Vec<Separator> {
        self.place().1
    }
}

#[cfg(test)]
mod tests {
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

    fn assert_exact_cover(layout: &Layout) {
        let Size { cols, rows } = layout.size();
        let mut seen = vec![0u8; usize::from(cols) * usize::from(rows)];
        let rects = layout
            .rects()
            .into_iter()
            .map(|(_, rect)| rect)
            .chain(layout.separators().into_iter().map(|s| s.rect));
        for rect in rects {
            assert!(rect.cols >= 1 && rect.rows >= 1, "{rect:?}");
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
}
