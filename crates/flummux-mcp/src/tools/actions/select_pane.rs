//! `select-pane`: makes a pane active, or moves the selection from one.

use crate::tools::Hints;
use flummux_protocol::{AgentRequest, PaneDirection, PaneStep};
use rmcp::schemars::JsonSchema;
use serde::Deserialize;

/// Which pane, and whether to move from it.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {
    /// The pane to select, or to move from when `step` is given, by its id,
    /// like "%3". Defaults to the pane this agent runs in.
    target: Option<String>,
    /// Moves the selection from the target instead of selecting it: to the
    /// neighbour above, below, left or right, to the next or previous pane in
    /// layout order, or to the pane that was active before. Defaults to
    /// selecting the target.
    step: Option<Step>,
}

/// A move of the selection.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "lowercase")]
enum Step {
    /// The neighbour above.
    Up,
    /// The neighbour below.
    Down,
    /// The neighbour to the left.
    Left,
    /// The neighbour to the right.
    Right,
    /// The next pane in layout order.
    Next,
    /// The previous pane in layout order.
    Previous,
    /// The pane that was active before.
    Last,
}

impl From<Step> for PaneStep {
    fn from(step: Step) -> PaneStep {
        match step {
            Step::Up => PaneStep::Towards(PaneDirection::Up),
            Step::Down => PaneStep::Towards(PaneDirection::Down),
            Step::Left => PaneStep::Towards(PaneDirection::Left),
            Step::Right => PaneStep::Towards(PaneDirection::Right),
            Step::Next => PaneStep::Next,
            Step::Previous => PaneStep::Previous,
            Step::Last => PaneStep::Last,
        }
    }
}

target_params!(Params => Pane);

target_tool!(
    SelectPane,
    "select-pane",
    Params,
    "Makes a flummux pane the active pane of its window, or moves \
        the selection from a pane to a neighbour. Kind pane.focus: denied by default, since it \
        moves what the person sees; the person's [agents] policy must allow it.",
    hints: Hints::SETS,
    |target, params| {
        Ok(AgentRequest::SelectPane {
            pane: target,
            step: params.step.map(PaneStep::from),
        })
    }
);
