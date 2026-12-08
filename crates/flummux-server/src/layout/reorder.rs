//! Swapping and rotating panes: relabelling leaves, never moving a border.

use super::{Layout, LayoutError, Node, cycle};
use crate::model::PaneId;

impl Node {
    /// Replaces every pane `id` below this node with `f(id)`.
    fn relabel(&mut self, f: &mut impl FnMut(PaneId) -> PaneId) {
        match self {
            Self::Pane(id) => *id = f(*id),
            Self::Split { first, second, .. } => {
                first.relabel(f);
                second.relabel(f);
            }
        }
    }
}

impl Layout {
    /// Exchanges the places of `a` and `b`: each takes the other's rectangle
    /// and position in the layout order. Nothing else moves.
    pub(crate) fn swap(&mut self, a: PaneId, b: PaneId) -> Result<(), LayoutError> {
        for pane in [a, b] {
            if !self.root.contains(pane) {
                return Err(LayoutError::PaneNotFound(pane));
            }
        }
        self.root.relabel(&mut |id| match id {
            id if id == a => b,
            id if id == b => a,
            id => id,
        });
        Ok(())
    }

    /// Moves every pane one place back in the layout order, the first to the
    /// last place, or one place on, the last to the first, if `down`.
    /// Rectangles stay where they are.
    pub(crate) fn rotate(&mut self, down: bool) {
        let order = self.panes();
        self.root
            .relabel(&mut |id| cycle(&order, id, !down).unwrap_or(id));
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{P0, P1, P2, r, size, three, two};
    use crate::command::{Axis, Preset};
    use crate::layout::{Layout, LayoutError, MainPane};
    use crate::model::PaneId;

    #[test]
    fn swap_exchanges_places_and_nothing_else() {
        let mut layout = three();
        let separators = layout.separators();
        layout.swap(P0, P2).unwrap();
        assert_eq!(
            layout.rects(),
            [
                (P2, r(0, 0, 40, 24)),
                (P1, r(41, 0, 39, 12)),
                (P0, r(41, 13, 39, 11))
            ]
        );
        assert_eq!(layout.separators(), separators);
    }

    #[test]
    fn swap_with_a_missing_pane_changes_nothing() {
        let mut layout = three();
        let before = layout.clone();
        assert_eq!(
            layout.swap(P0, PaneId(9)),
            Err(LayoutError::PaneNotFound(PaneId(9)))
        );
        assert_eq!(
            layout.swap(PaneId(8), P0),
            Err(LayoutError::PaneNotFound(PaneId(8)))
        );
        assert_eq!(layout, before);
        layout.swap(P1, P1).unwrap();
        assert_eq!(layout, before);
    }

    #[test]
    fn rotate_up_moves_each_pane_one_place_back() {
        let mut layout = three();
        let rects: Vec<_> = layout.rects().into_iter().map(|(_, rect)| rect).collect();
        layout.rotate(false);
        assert_eq!(layout.panes(), [P1, P2, P0]);
        let after: Vec<_> = layout.rects().into_iter().map(|(_, rect)| rect).collect();
        assert_eq!(after, rects);

        let mut layout = three();
        layout.rotate(true);
        assert_eq!(layout.panes(), [P2, P0, P1]);
    }

    #[test]
    fn rotating_one_pane_changes_nothing() {
        let mut layout = Layout::new(P0, size(80, 24));
        layout.rotate(true);
        assert_eq!(layout.panes(), [P0]);
        let mut layout = two(Axis::LeftRight);
        layout.rotate(true);
        layout.rotate(false);
        assert_eq!(layout.panes(), [P0, P1]);
    }

    #[test]
    fn rotate_keeps_the_last_preset() {
        let mut layout = three();
        layout.arrange(Preset::Tiled, MainPane::default());
        layout.rotate(false);
        assert_eq!(layout.last_preset(), Some(Preset::Tiled));
        layout.swap(P0, P1).unwrap();
        assert_eq!(layout.last_preset(), Some(Preset::Tiled));
    }
}
