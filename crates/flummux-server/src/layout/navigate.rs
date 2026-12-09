//! Moving between panes and resizing them.

use std::cmp::Reverse;

use super::{Bounds, Layout, LayoutError, Node, Rect, SEPARATOR};
use crate::command::{Axis, Direction};
use crate::model::PaneId;

/// A split on the way to a pane, on the axis being resized.
struct Border {
    /// How many splits lie above it on the route to the pane.
    depth: usize,
    in_second: bool,
    bounds: Bounds,
    first_len: u16,
}

impl Border {
    /// The first child's length after moving the separator `cells` in `dir`.
    fn moved(&self, dir: Direction, cells: u16) -> u16 {
        let first = u64::from(self.first_len);
        let target = match dir {
            Direction::Left | Direction::Up => first.saturating_sub(u64::from(cells)),
            Direction::Right | Direction::Down => first + u64::from(cells),
        };
        self.bounds.clamp(target)
    }
}

impl Node {
    /// Looks for `pane` below this node, which fills `rect`. On success
    /// `route` holds the way to it (`true` for the second child) and
    /// `borders` the splits on `axis` along the way, nearest first.
    fn route_to(
        &self,
        rect: Rect,
        pane: PaneId,
        axis: Axis,
        route: &mut Vec<bool>,
        borders: &mut Vec<Border>,
    ) -> bool {
        let Some(div) = self.divide(rect) else {
            return matches!(self, Self::Pane(id) if *id == pane);
        };
        let depth = route.len();
        for (in_second, child, child_rect) in [
            (false, div.first, div.rects[0]),
            (true, div.second, div.rects[2]),
        ] {
            route.push(in_second);
            if child.route_to(child_rect, pane, axis, route, borders) {
                if div.axis == axis {
                    borders.push(Border {
                        depth,
                        in_second,
                        bounds: div.bounds,
                        first_len: div.first_len,
                    });
                }
                return true;
            }
            route.pop();
        }
        false
    }

    /// Records the separator position of the split reached by `route`.
    fn set_border(&mut self, route: &[bool], first_cells: u16, reference: u16) {
        match (self, route.split_first()) {
            (Self::Split { first, second, .. }, Some((&in_second, rest))) => {
                let child = if in_second { second } else { first };
                child.set_border(rest, first_cells, reference);
            }
            (
                Self::Split {
                    first_cells: cells,
                    reference: base,
                    ..
                },
                None,
            ) => {
                *cells = first_cells;
                *base = reference;
            }
            (Self::Pane(_), _) => {}
        }
    }
}

/// The span of `rect` along `axis`, as start and end.
fn span(rect: Rect, axis: Axis) -> (u16, u16) {
    match axis {
        Axis::LeftRight => (rect.col, rect.right()),
        Axis::TopBottom => (rect.row, rect.bottom()),
    }
}

/// How many cells two spans share.
fn overlap(a: (u16, u16), b: (u16, u16)) -> u16 {
    a.1.min(b.1).saturating_sub(a.0.max(b.0))
}

pub(super) fn other(axis: Axis) -> Axis {
    match axis {
        Axis::LeftRight => Axis::TopBottom,
        Axis::TopBottom => Axis::LeftRight,
    }
}

/// The item after `from` in `items`, or before it if not `forward`,
/// wrapping. `None` if `from` is missing or the only item.
pub(crate) fn cycle<T: Copy + PartialEq>(items: &[T], from: T, forward: bool) -> Option<T> {
    let at = items.iter().position(|&item| item == from)?;
    let to = if forward {
        (at + 1) % items.len()
    } else {
        (at + items.len() - 1) % items.len()
    };
    (to != at).then(|| items[to])
}

impl Layout {
    /// The pane to move to from `pane` in `dir`, wrapping at the window edge.
    /// Of the panes in the way, the one sharing most of `pane`'s side wins,
    /// then the one nearest the top or left.
    pub(crate) fn neighbour(&self, pane: PaneId, dir: Direction) -> Option<PaneId> {
        let rects = self.rects();
        let from = rects.iter().find(|(id, _)| *id == pane)?.1;
        let (along, across) = (dir.axis(), other(dir.axis()));
        let (start, end) = span(from, along);
        let window = span(self.whole(), along).1;
        let forward = matches!(dir, Direction::Right | Direction::Down);
        let wraps = if forward { end == window } else { start == 0 };
        let in_the_way = |rect: Rect| {
            let (s, e) = span(rect, along);
            match (forward, wraps) {
                (true, true) => s == 0,
                (true, false) => s == end + SEPARATOR,
                (false, true) => e == window,
                (false, false) => e == start - SEPARATOR,
            }
        };
        rects
            .into_iter()
            .filter(|&(id, rect)| id != pane && in_the_way(rect))
            .map(|(id, rect)| (overlap(span(from, across), span(rect, across)), id, rect))
            .filter(|&(shared, ..)| shared > 0)
            .max_by_key(|&(shared, _, rect)| (shared, Reverse(span(rect, across).0)))
            .map(|(_, id, _)| id)
    }

    /// The pane after `pane` in tree order, wrapping.
    pub(crate) fn next(&self, pane: PaneId) -> Option<PaneId> {
        self.step(pane, true)
    }

    /// The pane before `pane` in tree order, wrapping.
    pub(crate) fn previous(&self, pane: PaneId) -> Option<PaneId> {
        self.step(pane, false)
    }

    fn step(&self, pane: PaneId, forward: bool) -> Option<PaneId> {
        cycle(&self.panes(), pane, forward)
    }

    /// Moves a border of `pane` `cells` cells in `dir`: the one after it if
    /// it has one on that axis, otherwise the one before it. Does nothing if
    /// it has no border on that axis.
    pub(crate) fn resize_pane(
        &mut self,
        pane: PaneId,
        dir: Direction,
        cells: u16,
    ) -> Result<(), LayoutError> {
        let (mut route, mut borders) = (Vec::new(), Vec::new());
        let whole = self.whole();
        if !self
            .root
            .route_to(whole, pane, dir.axis(), &mut route, &mut borders)
        {
            return Err(LayoutError::PaneNotFound(pane));
        }
        let chosen = borders
            .iter()
            .find(|border| !border.in_second)
            .or(borders.first());
        if let Some(border) = chosen {
            let first = border.moved(dir, cells);
            if first != border.first_len {
                self.root
                    .set_border(&route[..border.depth], first, border.bounds.avail);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{P0, P1, P2, r, size, three, two};
    use crate::command::{Axis, Direction};
    use crate::layout::{Layout, LayoutError};
    use crate::model::PaneId;

    #[test]
    fn neighbour_across_separators() {
        let l = three();
        assert_eq!(l.neighbour(P0, Direction::Right), Some(P1));
        assert_eq!(l.neighbour(P2, Direction::Up), Some(P1));
        assert_eq!(l.neighbour(P1, Direction::Left), Some(P0));
        assert_eq!(l.neighbour(P1, Direction::Down), Some(P2));
    }

    #[test]
    fn neighbour_wraps_at_window_edges() {
        let l = three();
        assert_eq!(l.neighbour(P1, Direction::Up), Some(P2));
        assert_eq!(l.neighbour(P0, Direction::Left), Some(P1));
        assert_eq!(l.neighbour(P0, Direction::Up), None);
        assert_eq!(l.neighbour(P2, Direction::Right), Some(P0));
        assert_eq!(l.neighbour(PaneId(9), Direction::Right), None);
    }

    #[test]
    fn next_and_previous_wrap_in_tree_order() {
        let l = three();
        assert_eq!(l.next(P2), Some(P0));
        assert_eq!(l.previous(P0), Some(P2));
        assert_eq!(l.next(P0), Some(P1));
        assert_eq!(l.previous(P2), Some(P1));
        assert_eq!(l.next(PaneId(9)), None);
        let single = Layout::new(P0, size(80, 24));
        assert_eq!(single.next(P0), None);
        assert_eq!(single.previous(P0), None);
    }

    fn cols(l: &Layout) -> Vec<u16> {
        l.rects().iter().map(|(_, rect)| rect.cols).collect()
    }

    #[test]
    fn resize_moves_the_border_after_the_pane_or_else_before_it() {
        for pane in [P0, P1] {
            let mut l = two(Axis::LeftRight);
            l.resize_pane(pane, Direction::Right, 5).unwrap();
            assert_eq!(cols(&l), [45, 34], "resizing {pane:?}");
        }
    }

    #[test]
    fn resize_clamps_to_minimum() {
        let mut l = two(Axis::LeftRight);
        l.resize_pane(P0, Direction::Left, 100).unwrap();
        assert_eq!(cols(&l), [1, 78]);
        l.resize_pane(P0, Direction::Right, 1000).unwrap();
        assert_eq!(cols(&l), [78, 1]);
    }

    #[test]
    fn resize_reaches_ancestor_on_the_axis() {
        let mut l = three();
        l.resize_pane(P2, Direction::Left, 3).unwrap();
        assert_eq!(cols(&l), [37, 42, 42]);
    }

    #[test]
    fn resize_prefers_the_border_after_the_pane() {
        let mut l = three();
        l.resize_pane(P1, Direction::Down, 2).unwrap();
        assert_eq!(l.rect_of(P1), Some(r(41, 0, 39, 14)));
        assert_eq!(l.rect_of(P2), Some(r(41, 15, 39, 9)));
    }

    #[test]
    fn resize_without_border_on_axis_is_a_noop() {
        let mut l = two(Axis::LeftRight);
        let before = l.rects();
        assert_eq!(l.resize_pane(P0, Direction::Up, 1), Ok(()));
        assert_eq!(l.rects(), before);
    }

    #[test]
    fn resize_unknown_pane_errors() {
        let mut l = two(Axis::LeftRight);
        assert_eq!(
            l.resize_pane(PaneId(9), Direction::Left, 1),
            Err(LayoutError::PaneNotFound(PaneId(9)))
        );
    }

    #[test]
    fn resized_proportion_survives_window_resize() {
        let mut l = two(Axis::LeftRight);
        l.resize_pane(P0, Direction::Right, 5).unwrap();
        l.set_size(size(40, 24));
        l.set_size(size(80, 24));
        assert_eq!(cols(&l), [45, 34]);
    }

    #[test]
    fn resize_at_another_size_resets_the_reference() {
        let mut l = two(Axis::LeftRight);
        l.set_size(size(40, 24));
        l.resize_pane(P0, Direction::Right, 5).unwrap();
        assert_eq!(cols(&l), [25, 14]);
        l.set_size(size(80, 24));
        assert_eq!(cols(&l), [51, 28]);
    }

    #[test]
    fn resize_that_cannot_move_the_border_keeps_the_proportion() {
        let mut l = two(Axis::LeftRight);
        l.set_size(size(4, 24));
        assert_eq!(cols(&l), [2, 1]);
        l.resize_pane(P0, Direction::Right, 1).unwrap();
        l.set_size(size(80, 24));
        assert_eq!(cols(&l), [40, 39]);
    }

    /// The widest window possible, with `P0` split left to right to put
    /// each of `news` beside it in turn.
    fn widest(news: &[PaneId]) -> Layout {
        let mut l = Layout::new(P0, size(u16::MAX, 1));
        for &new in news {
            l.split(P0, new, Axis::LeftRight).unwrap();
        }
        l
    }

    #[test]
    fn widest_window_scales_a_border_moved_to_the_edge() {
        let mut l = widest(&[P1]);
        l.resize_pane(P0, Direction::Right, u16::MAX).unwrap();
        assert_eq!(cols(&l), [u16::MAX - 2, 1]);
    }

    #[test]
    fn neighbour_left_beside_a_pane_at_the_widest_edge() {
        let l = widest(&[P2, P1]);
        assert_eq!(l.neighbour(P1, Direction::Left), Some(P0));
    }

    #[test]
    fn border_after_the_pane_beats_a_nearer_border_before_it() {
        let mut l = Layout::new(P0, size(80, 24));
        l.split(P0, P2, Axis::LeftRight).unwrap();
        l.split(P0, P1, Axis::LeftRight).unwrap();
        assert_eq!(cols(&l), [20, 19, 39]);
        l.resize_pane(P1, Direction::Right, 5).unwrap();
        assert_eq!(l.rect_of(P2).map(|rect| rect.cols), Some(34));
    }
}
