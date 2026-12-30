//! How the panes of a window are arranged.

use serde::{Deserialize, Serialize};

/// How the two panes of a split are arranged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SplitAxis {
    /// Side by side, divided by a vertical separator (tmux
    /// `split-window -h`).
    LeftRight,
    /// One above the other, divided by a horizontal separator (tmux
    /// `split-window -v`).
    TopBottom,
}

/// A direction in a window's layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PaneDirection {
    /// Towards the top.
    Up,
    /// Towards the bottom.
    Down,
    /// Towards the left.
    Left,
    /// Towards the right.
    Right,
}

impl PaneDirection {
    /// The axis along which this direction moves.
    #[must_use]
    pub fn axis(self) -> SplitAxis {
        match self {
            Self::Left | Self::Right => SplitAxis::LeftRight,
            Self::Up | Self::Down => SplitAxis::TopBottom,
        }
    }

    /// The other direction along the same axis.
    #[must_use]
    pub fn opposite(self) -> PaneDirection {
        match self {
            Self::Up => Self::Down,
            Self::Down => Self::Up,
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

/// One of tmux's preset layouts, in the order `next-layout` visits them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PresetLayout {
    /// Every pane side by side, full height.
    EvenHorizontal,
    /// Every pane stacked, full width.
    EvenVertical,
    /// The first pane on top, the others side by side below it.
    MainHorizontal,
    /// The others side by side on top, the first pane below them.
    MainHorizontalMirrored,
    /// The first pane on the left, the others stacked to its right.
    MainVertical,
    /// The others stacked on the left, the first pane to their right.
    MainVerticalMirrored,
    /// Rows of equal columns.
    Tiled,
}
