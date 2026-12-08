//! `select-layout`: arranges the panes of a window as a preset layout.

use flummux_protocol::{AgentRequest, LayoutStep, PresetLayout};
use rmcp::schemars::JsonSchema;
use serde::Deserialize;

/// Which window, and how to arrange it.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {
    /// The window, by its id, like "@1". Defaults to the window that holds
    /// the pane this agent runs in.
    target: Option<String>,
    /// The layout: one of the seven names, or "next" or "previous" for the
    /// one after or before the layout last applied to the window, wrapping
    /// (the first when none was).
    layout: Layout,
}

/// An arrangement of the panes of a window.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "kebab-case")]
enum Layout {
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
    /// The layout after the last one applied, in the order above.
    Next,
    /// The layout before the last one applied, in the order above.
    Previous,
}

impl From<Layout> for LayoutStep {
    fn from(layout: Layout) -> LayoutStep {
        match layout {
            Layout::EvenHorizontal => LayoutStep::Preset(PresetLayout::EvenHorizontal),
            Layout::EvenVertical => LayoutStep::Preset(PresetLayout::EvenVertical),
            Layout::MainHorizontal => LayoutStep::Preset(PresetLayout::MainHorizontal),
            Layout::MainHorizontalMirrored => {
                LayoutStep::Preset(PresetLayout::MainHorizontalMirrored)
            }
            Layout::MainVertical => LayoutStep::Preset(PresetLayout::MainVertical),
            Layout::MainVerticalMirrored => LayoutStep::Preset(PresetLayout::MainVerticalMirrored),
            Layout::Tiled => LayoutStep::Preset(PresetLayout::Tiled),
            Layout::Next => LayoutStep::Next,
            Layout::Previous => LayoutStep::Previous,
        }
    }
}

target_params!(Params => Window);

target_tool!(
    SelectLayout,
    "select-layout",
    Params,
    concat!(
        "Arranges the panes of a flummux window as one of tmux's preset layouts, like tmux \
            `select-layout`, `next-layout` and `previous-layout`. It moves and resizes every \
            pane and unzooms the window. The first pane in the window's order is the main pane \
            of the main-* layouts. Kind window.layout: allowed on windows whose every pane \
            this agent created, denied on others by default; unzooming a pane this agent did \
            not create also needs pane.zoom. ",
        missing_target!("window"),
    ),
    |target, params| {
        Ok(AgentRequest::SelectLayout {
            window: target,
            layout: params.layout.into(),
        })
    }
);
