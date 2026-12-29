//! `report-state`: says what the agent is doing, for the pane it runs in.

use flummux_protocol::{AgentRequest, ReportedState};
use rmcp::schemars::JsonSchema;
use serde::Deserialize;

use crate::tools::Hints;

/// What to report.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {
    /// `working` when you start on something, `waiting` when you cannot go on
    /// without the person, `idle` when you are done.
    state: Reported,
}

/// A [`ReportedState`] as the tool spells it.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "lowercase")]
enum Reported {
    Working,
    Waiting,
    Idle,
}

impl From<Reported> for ReportedState {
    fn from(state: Reported) -> ReportedState {
        match state {
            Reported::Working => ReportedState::Working,
            Reported::Waiting => ReportedState::Waiting,
            Reported::Idle => ReportedState::Idle,
        }
    }
}

params_tool!(
    ReportState,
    "report-state",
    Params,
    "Tells flummux what you are doing, for the pane this agent runs in: `working`, `waiting` or \
        `idle`. The last report of any agent in the pane counts, until the last of them \
        disconnects. You need not report `waiting` for a `prompt-user` question or a \
        confirmation: the pane counts as waiting while one is open. It moves no focus and has no \
        target: you can only report for your own pane. Kind agent.state: allowed by default. An \
        error if this agent was not started inside a pane.",
    hints: Hints::SETS,
    |params| Ok(AgentRequest::ReportState {
        state: params.state.into()
    })
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::test_support::{assert_invalid, assert_requests, finished};
    use flummux_protocol::AgentReply;
    use serde_json::json;

    #[test]
    fn it_reports_one_of_three_states_and_takes_no_target() {
        let report = |state| AgentRequest::ReportState { state };
        assert_requests::<ReportState>(&[
            (json!({"state": "working"}), report(ReportedState::Working)),
            (json!({"state": "waiting"}), report(ReportedState::Waiting)),
            (json!({"state": "idle"}), report(ReportedState::Idle)),
        ]);
        assert_invalid::<ReportState>(&[
            json!({}),
            json!({"state": "finished"}),
            json!({"state": "unknown"}),
            json!({"state": "Working"}),
            json!({"state": "working", "target": "%1"}),
        ]);
        assert_eq!(
            finished::<ReportState>(&json!({"state": "idle"}), AgentReply::Done),
            Ok(json!({}))
        );
    }
}
