//! The bindings that arrange the panes of a window, break a pane out of one
//! or join a pane to one, with the panes they name not yet resolved.

use super::{PaneRef, WindowRef};
use crate::command::{Axis, LayoutChoice};

/// What a command that arranges panes asks for, before its targets are
/// resolved against the state (`State::arrange_command`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Arrange {
    /// `select-layout`, `next-layout` or `previous-layout`.
    Layout {
        /// A pane of the window to arrange, or the window itself; the
        /// current window when `None`.
        target: Option<PaneRef>,
        /// Which arrangement.
        choice: LayoutChoice,
    },
    /// `swap-pane`.
    Swap {
        /// The pane that takes the source's place, and becomes active when
        /// `focus`; the current pane when `None`.
        target: Option<PaneRef>,
        /// The pane it changes places with.
        source: SwapSource,
        /// Whether the target becomes the active pane (no `-d`).
        focus: bool,
    },
    /// `rotate-window`.
    Rotate {
        /// The window to rotate; the current one when `None`.
        target: Option<WindowRef>,
        /// Whether each pane moves one place on (`-D`) rather than back.
        down: bool,
    },
    /// `break-pane`: move a pane into a window of its own.
    Break {
        /// The pane that moves, to the current session; the active pane, in
        /// its own session, when `None`.
        source: Option<PaneRef>,
        /// Whether the pane's window becomes the active one (no `-d`).
        focus: bool,
    },
    /// `join-pane`: move one pane beside another.
    Join {
        /// The pane that moves; the active pane when `None`.
        source: Option<PaneRef>,
        /// The pane it is put beside; the active pane when `None`.
        target: Option<PaneRef>,
        /// How the two are arranged: the moved pane goes right of or below.
        axis: Axis,
        /// Whether the moved pane becomes its window's active pane and that
        /// window the current one.
        focus: bool,
    },
}

/// The pane a `swap-pane` exchanges places with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SwapSource {
    /// Neither `-s`, `-U` nor `-D` was given: the current pane.
    Current,
    /// `-s`: this pane.
    Pane(PaneRef),
    /// `-D`: the pane after the target in layout order, wrapping.
    Next,
    /// `-U`: the pane before the target in layout order, wrapping.
    Previous,
}
