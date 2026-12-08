//! The commands of the action requests that arrange the panes of a window:
//! a layout and a swap.

use flummux_protocol::{LayoutStep, PresetLayout, SwapWith};

use crate::command::{Command, LayoutChoice, Preset};
use crate::model::{PaneId, WindowId};
use crate::state::State;

/// The command that arranges `window` as `step` says.
pub(super) fn layout(window: WindowId, step: LayoutStep) -> Command {
    let choice = match step {
        LayoutStep::Preset(preset) => LayoutChoice::Preset(preset_of(preset)),
        LayoutStep::Next => LayoutChoice::Next,
        LayoutStep::Previous => LayoutChoice::Previous,
    };
    Command::SelectLayout { window, choice }
}

/// The command that exchanges the places of `pane` and the pane `with`
/// names, making `pane` the active pane if `focus`.
///
/// A pane that does not exist is its own partner, so that policy answers
/// for the swap before it fails for want of the pane.
pub(super) fn swap(state: &State, pane: PaneId, with: SwapWith, focus: bool) -> Command {
    let with = match with {
        SwapWith::Pane(other) => PaneId(other),
        SwapWith::Next => state.pane_beside(pane, true).unwrap_or(pane),
        SwapWith::Previous => state.pane_beside(pane, false).unwrap_or(pane),
    };
    Command::SwapPane { pane, with, focus }
}

/// The preset `preset` names.
fn preset_of(preset: PresetLayout) -> Preset {
    match preset {
        PresetLayout::EvenHorizontal => Preset::EvenHorizontal,
        PresetLayout::EvenVertical => Preset::EvenVertical,
        PresetLayout::MainHorizontal => Preset::MainHorizontal,
        PresetLayout::MainHorizontalMirrored => Preset::MainHorizontalMirrored,
        PresetLayout::MainVertical => Preset::MainVertical,
        PresetLayout::MainVerticalMirrored => Preset::MainVerticalMirrored,
        PresetLayout::Tiled => Preset::Tiled,
    }
}
