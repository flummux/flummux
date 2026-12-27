//! The pane layout of a window: a binary tree of splits and its geometry.

mod navigate;
mod preset;
mod reorder;

pub(crate) use navigate::cycle;
pub(crate) use preset::MainPane;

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
    /// The rectangle of `size` whose top left is the origin.
    pub(crate) const fn at_origin(size: Size) -> Self {
        Self {
            col: 0,
            row: 0,
            cols: size.cols,
            rows: size.rows,
        }
    }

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

    /// This rectangle extended by `by` cells on every side, stopping at
    /// column and row 0 and at `u16::MAX`.
    pub(crate) fn grown(self, by: u16) -> Self {
        let col = self.col.saturating_sub(by);
        let row = self.row.saturating_sub(by);
        Self {
            col,
            row,
            cols: self.col.saturating_add(self.cols).saturating_add(by) - col,
            rows: self.row.saturating_add(self.rows).saturating_add(by) - row,
        }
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
    last_preset: Option<crate::command::Preset>,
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
    fn clamp(self, first: u64) -> u16 {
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
    bounds: Bounds,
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
        let scaled = (u64::from(*first_cells) * u64::from(bounds.avail) * 2
            + u64::from(*reference))
            / (u64::from(*reference) * 2);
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
            last_preset: None,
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

    /// The whole window, as a rectangle at the origin.
    pub(crate) fn whole(&self) -> Rect {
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

    /// The rectangle of `pane`, if it is in the layout.
    pub(crate) fn rect_of(&self, pane: PaneId) -> Option<Rect> {
        self.rects()
            .into_iter()
            .find_map(|(id, rect)| (id == pane).then_some(rect))
    }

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
mod tests;
