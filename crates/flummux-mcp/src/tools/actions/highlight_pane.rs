//! `highlight-pane`: pulses a pane's border and ripples its cells to draw the
//! person's eye to it.

use crate::tools::seconds::millis;
use flummux_protocol::{AgentRequest, HIGHLIGHT_MS_RANGE};
use rmcp::schemars::JsonSchema;
use serde::Deserialize;

/// Which pane, and for how long.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {
    /// The pane, by its id, like "%3". Defaults to the pane this agent runs
    /// in.
    target: Option<String>,
    /// Seconds the pulse runs: 0.1 to 10, default 3.
    duration: Option<f64>,
}

target_params!(Params => Pane);

target_tool!(
    HighlightPane,
    "highlight-pane",
    Params,
    concat!(
        "Draws the person's eye to a flummux pane for `duration` seconds (default 3, from 0.1 \
            to 10): its border pulses and a ripple moves from its edge, inward across its cells by \
            default, or outward across its neighbours' cells or both if the person's \
            `highlight-ripple-direction` says so, all in the `highlight-pane-colour`, which tells \
            it apart from the pulse an agent's typing makes. If the pane is not on show, \
            because its window is not its session's active window or another pane is zoomed over \
            it, the status bar flags its window with `^` until a client shows the pane. It \
            changes no text in \
            the pane and moves no focus. Kind pane.highlight: allowed on panes this agent \
            created, denied on others by default; at most 5 highlights a minute. ",
        missing_target!(pane),
    ),
    |target, params| {
        let duration_ms = params
            .duration
            .map(|seconds| millis("duration", seconds, &HIGHLIGHT_MS_RANGE))
            .transpose()?;
        Ok(AgentRequest::HighlightPane {
            pane: target,
            duration_ms,
        })
    }
);

#[cfg(test)]
mod tests {
    use super::HighlightPane;
    use crate::tools::actions::tests::{prepare, request};
    use crate::tools::test_support::schema;
    use crate::tools::{InvalidParams, Tool};
    use flummux_protocol::{AgentRequest, DEFAULT_HIGHLIGHT_MS, HIGHLIGHT_MS_RANGE};
    use serde_json::json;

    fn highlight(pane: Option<u32>, duration_ms: Option<u32>) -> AgentRequest {
        AgentRequest::HighlightPane { pane, duration_ms }
    }

    #[test]
    fn defaults_leave_the_pane_and_the_time_to_the_server() {
        assert_eq!(request("highlight-pane", &json!({})), highlight(None, None));
    }

    #[test]
    fn the_target_and_the_seconds_map() {
        let args = json!({"target": "%3", "duration": 0.5});
        assert_eq!(
            request("highlight-pane", &args),
            highlight(Some(3), Some(500))
        );
        let longest = json!({"duration": 10});
        assert_eq!(
            request("highlight-pane", &longest),
            highlight(None, Some(10_000))
        );
        let shortest = json!({"duration": 0.1});
        assert_eq!(
            request("highlight-pane", &shortest),
            highlight(None, Some(100))
        );
    }

    #[test]
    fn out_of_range_durations_and_unknown_fields_are_refused() {
        let refused = "duration must be between 0.1 and 10 seconds".to_owned();
        for duration in [10.001, 0.05, -1.0] {
            let result = prepare("highlight-pane", &json!({ "duration": duration }));
            let Err(InvalidParams(message)) = result else {
                panic!("{duration} was accepted");
            };
            assert_eq!(message, refused, "{duration}");
        }
        assert!(prepare("highlight-pane", &json!({"effects": []})).is_err());
    }

    #[test]
    fn the_numbers_the_tool_quotes_are_the_servers() {
        assert_eq!(HIGHLIGHT_MS_RANGE, 100..=10_000);
        assert_eq!(DEFAULT_HIGHLIGHT_MS, 3_000);
        let schema = schema::<HighlightPane>();
        assert_eq!(
            schema["properties"]["duration"]["description"],
            "Seconds the pulse runs: 0.1 to 10, default 3."
        );
        let says = HighlightPane::DESCRIPTION;
        assert!(says.contains("(default 3, from 0.1 to 10)"), "{says}");
    }
}
