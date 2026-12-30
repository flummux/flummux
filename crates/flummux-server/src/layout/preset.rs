//! Preset layouts: tmux's seven arrangements, built as chains of splits.
//!
//! A row of n panes is n-1 nested splits, each storing the cells of its first
//! pane against the cells it divides, so the window's size at the time of
//! building reproduces tmux's cells exactly and a later resize scales them.

use flummux_protocol::Size;

use super::navigate::{cycle, other};
use super::{Layout, Node, SEPARATOR, extent};
use crate::command::{Axis, LayoutChoice, Named, Preset};
use crate::model::PaneId;

/// The size of the main pane of the `main-*` layouts, in cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MainPane {
    /// Columns of the main pane in `main-vertical` layouts.
    pub(crate) width: u16,
    /// Rows of the main pane in `main-horizontal` layouts.
    pub(crate) height: u16,
}

impl Default for MainPane {
    fn default() -> Self {
        Self {
            width: 80,
            height: 24,
        }
    }
}

impl Layout {
    /// The preset last applied to this layout, if any.
    pub(crate) fn last_preset(&self) -> Option<Preset> {
        self.last_preset
    }

    /// Applies the preset `choice` names. With none to apply (a re-apply
    /// before any preset), nothing changes.
    pub(crate) fn select(&mut self, choice: LayoutChoice, main: MainPane) {
        let last = self.last_preset();
        let preset = match choice {
            LayoutChoice::Preset(preset) => Some(preset),
            LayoutChoice::Next => {
                Some(last.map_or(Preset::EvenHorizontal, |last| step(last, true)))
            }
            LayoutChoice::Previous => Some(last.map_or(Preset::Tiled, |last| step(last, false))),
            LayoutChoice::Reapply => last,
        };
        if let Some(preset) = preset {
            self.arrange(preset, main);
        }
    }

    /// Lays the panes out as `preset`, the first pane in layout order being
    /// the main pane, and remembers it. A window too small for the preset
    /// grows to the smallest that fits it. Fewer than two panes: nothing
    /// changes.
    ///
    /// The mirrored presets put the main pane last in the layout order, as
    /// it is last on the screen; the next arrangement puts it first again.
    pub(crate) fn arrange(&mut self, preset: Preset, main: MainPane) {
        let mut panes = self.panes();
        if panes.len() < 2 {
            return;
        }
        if self.last_preset.is_some_and(is_mirrored) {
            panes.rotate_right(1);
        }
        let least = minimum(preset, panes.len());
        let size = Size {
            cols: self.requested.cols.max(least.cols),
            rows: self.requested.rows.max(least.rows),
        };
        if let Some(root) = build(preset, &panes, size, main) {
            self.root = root;
            self.last_preset = Some(preset);
        }
    }
}

/// The preset after `preset`, or before it if not `forward`, wrapping.
fn step(preset: Preset, forward: bool) -> Preset {
    cycle(Preset::ALL, preset, forward).unwrap_or(preset)
}

fn is_mirrored(preset: Preset) -> bool {
    matches!(
        preset,
        Preset::MainHorizontalMirrored | Preset::MainVerticalMirrored
    )
}

/// The cells `n` panes and the separators between them take along a line.
fn line(n: usize) -> u16 {
    u16::try_from((2 * n).saturating_sub(1)).unwrap_or(u16::MAX)
}

/// The separators between `n` panes in a line.
fn gaps(n: usize) -> u16 {
    u16::try_from(n.saturating_sub(1)).unwrap_or(u16::MAX)
}

/// The smallest window in which `preset` gives each of `n` panes a cell.
fn minimum(preset: Preset, n: usize) -> Size {
    match preset {
        Preset::EvenHorizontal => Size {
            cols: line(n),
            rows: 1,
        },
        Preset::EvenVertical => Size {
            cols: 1,
            rows: line(n),
        },
        Preset::MainHorizontal | Preset::MainHorizontalMirrored => Size {
            cols: line(n - 1),
            rows: 3,
        },
        Preset::MainVertical | Preset::MainVerticalMirrored => Size {
            cols: 3,
            rows: line(n - 1),
        },
        Preset::Tiled => {
            let (rows, cols) = tile_shape(n);
            Size {
                cols: line(cols),
                rows: line(rows),
            }
        }
    }
}

/// The tree of `preset` over `panes` (main pane first) in a window of `size`.
fn build(preset: Preset, panes: &[PaneId], size: Size, main: MainPane) -> Option<Node> {
    match preset {
        Preset::EvenHorizontal => even(Axis::LeftRight, panes, size.cols),
        Preset::EvenVertical => even(Axis::TopBottom, panes, size.rows),
        Preset::MainHorizontal | Preset::MainHorizontalMirrored => main_layout(
            Axis::TopBottom,
            is_mirrored(preset),
            panes,
            size,
            main.height,
        ),
        Preset::MainVertical | Preset::MainVerticalMirrored => main_layout(
            Axis::LeftRight,
            is_mirrored(preset),
            panes,
            size,
            main.width,
        ),
        Preset::Tiled => tiled(panes, size),
    }
}

fn leaves(panes: &[PaneId]) -> impl Iterator<Item = Node> {
    panes.iter().map(|&id| Node::Pane(id))
}

/// A line of panes along `axis` sharing `extent` cells equally.
fn even(axis: Axis, panes: &[PaneId], extent: u16) -> Option<Node> {
    let lens = spread(extent.saturating_sub(gaps(panes.len())), panes.len());
    chain(axis, leaves(panes).zip(lens).collect())
}

/// The main pane first, `wanted` cells along `axis`, and the other panes in
/// a line across it; mirrored, the other way round.
fn main_layout(
    axis: Axis,
    mirrored: bool,
    panes: &[PaneId],
    size: Size,
    wanted: u16,
) -> Option<Node> {
    let (main, others) = panes.split_first()?;
    let (main_len, others_len) = main_and_others(extent(size, axis), wanted);
    let across = other(axis);
    let lens = spread(
        extent(size, across).saturating_sub(gaps(others.len())),
        others.len(),
    );
    let line = chain(across, leaves(others).zip(lens).collect())?;
    let mut parts = vec![(Node::Pane(*main), main_len), (line, others_len)];
    if mirrored {
        parts.reverse();
    }
    chain(axis, parts)
}

/// tmux's split of a window `window` cells along the main axis: the main
/// pane gets `wanted` cells unless that leaves the others less than one.
fn main_and_others(window: u16, wanted: u16) -> (u16, u16) {
    let sy = window.saturating_sub(SEPARATOR);
    if wanted.saturating_add(1) >= sy {
        (if sy <= 2 { 1 } else { sy - 1 }, 1)
    } else {
        (wanted, sy - wanted)
    }
}

/// Rows and columns of tmux's tiled grid for `n` panes.
fn tile_shape(n: usize) -> (usize, usize) {
    let (mut rows, mut cols) = (1, 1);
    while rows * cols < n {
        rows += 1;
        if rows * cols < n {
            cols += 1;
        }
    }
    (rows, cols)
}

/// Rows of equal columns.
fn tiled(panes: &[PaneId], size: Size) -> Option<Node> {
    let (rows, cols) = tile_shape(panes.len());
    let lines: Vec<&[PaneId]> = panes.chunks(cols).collect();
    let heights = grid(size.rows, rows, lines.len());
    let parts = lines
        .into_iter()
        .zip(heights)
        .map(|(row, height)| {
            let widths = grid(size.cols, cols, row.len());
            chain(Axis::LeftRight, leaves(row).zip(widths).collect()).map(|node| (node, height))
        })
        .collect::<Option<Vec<_>>>()?;
    chain(Axis::TopBottom, parts)
}

/// `parts`, each with its cells along `axis`, as right-nested splits whose
/// stored proportions give every part exactly those cells.
fn chain(axis: Axis, parts: Vec<(Node, u16)>) -> Option<Node> {
    let mut rest: Option<(Node, u16)> = None;
    for (first, len) in parts.into_iter().rev() {
        rest = Some(match rest {
            None => (first, len),
            Some((second, rest_len)) => (
                Node::Split {
                    axis,
                    first_cells: len,
                    reference: len + rest_len,
                    first: Box::new(first),
                    second: Box::new(second),
                },
                len + SEPARATOR + rest_len,
            ),
        });
    }
    rest.map(|(node, _)| node)
}

/// `total` cells shared by `n` parts, the remainder going one cell each to
/// the first parts. `n` is at least 1.
fn spread(total: u16, n: usize) -> Vec<u16> {
    let count = u16::try_from(n).unwrap_or(u16::MAX).max(1);
    let (base, extra) = (total / count, usize::from(total % count));
    (0..n).map(|i| base + u16::from(i < extra)).collect()
}

/// The cells of `n` parts of a line of `slots` equal parts in `extent`
/// cells: all but the last as wide as a slot, the last whatever remains.
fn grid(extent: u16, slots: usize, n: usize) -> Vec<u16> {
    let slot_count = u16::try_from(slots).unwrap_or(u16::MAX).max(1);
    let each = extent.saturating_sub(slot_count - 1) / slot_count;
    let before = n.saturating_sub(1);
    let used = gaps(n).saturating_add(each.saturating_mul(gaps(n)));
    let mut lens = vec![each; before];
    lens.push(extent.saturating_sub(used));
    lens
}

#[cfg(test)]
mod tests;
