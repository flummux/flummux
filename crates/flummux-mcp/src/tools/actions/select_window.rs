//! `select-window`: makes a window its session's active window.

use super::params::WindowTarget;
use crate::tools::Hints;
use flummux_protocol::AgentRequest;

target_tool!(
    SelectWindow,
    "select-window",
    WindowTarget,
    "Makes a flummux window the active window of its session. Kind window.focus: denied by \
        default, since it moves what the person sees; the person's [agents] policy must allow it.",
    hints: Hints::SETS,
    |target, _params| Ok(AgentRequest::SelectWindow { window: target })
);
