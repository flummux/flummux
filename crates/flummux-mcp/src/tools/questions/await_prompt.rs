//! `await-prompt`: waits for a question an earlier call left open.

use super::seconds_to_wait;
use crate::tools::ReplyKind;
use flummux_protocol::AgentRequest;
use rmcp::schemars::JsonSchema;
use serde::Deserialize;

/// Which question, and how long to wait for it.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {
    /// The `id` you gave the question in `prompt-user`.
    id: String,
    /// Seconds this call waits before it returns `pending` again, counted
    /// from the call: 1 to 86400, fractions allowed.
    #[schemars(range(min = 1, max = 86_400))]
    wait: f64,
}

params_tool!(
    AwaitPrompt,
    "await-prompt",
    Params,
    "Waits for a question you asked with `prompt-user` whose call returned {\"result\": \
        \"pending\"}, and returns what `prompt-user` would: the answer, why there is none, or \
        `pending` again once `wait` seconds have passed. After every `pending`, call it again \
        straight away with the same `id`, until you get another result: a question for which no \
        call has waited for 30 seconds is taken down, and its result is lost. If the person \
        answers between two calls, the next one returns that at once. A result is given once. \
        If you no longer need the answer, call `withdraw-prompt` instead. It is an error if \
        another call already waits for the question, or if there is no such question: it was \
        never asked on this connection, was withdrawn, or its result was already given or \
        dropped. Cancelling this call leaves the question open for those 30 seconds. Always \
        allowed: it needs no permission.",
    reply: ReplyKind::Prompted,
    invalid_is_tool_error: true,
    |params| Ok(AgentRequest::AwaitPrompt {
        wait_ms: seconds_to_wait(params.wait)?,
        id: params.id,
    })
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::Tool;
    use crate::tools::test_support::{assert_invalid, finished, refusal, request, schema};
    use flummux_protocol::{AgentReply, PromptEnd};
    use serde_json::json;

    #[test]
    fn it_takes_an_id_and_a_wait_and_returns_what_the_question_does() {
        let args = json!({"id": "q1", "wait": 1.5});
        assert_eq!(
            request::<AwaitPrompt>(&args),
            AgentRequest::AwaitPrompt {
                id: "q1".into(),
                wait_ms: 1_500,
            }
        );
        let pending = AgentReply::Prompted {
            end: PromptEnd::Pending,
        };
        assert_eq!(
            finished::<AwaitPrompt>(&args, pending),
            Ok(json!({"result": "pending"}))
        );
        assert_invalid::<AwaitPrompt>(&[
            json!({"id": "q1"}),
            json!({"wait": 1}),
            json!({"id": "q1", "wait": null}),
            json!({"id": "q1", "wait": "1"}),
            json!({"id": "q1", "wait": 1, "timeout": 1}),
        ]);
        for wait in [json!(0), json!(0.5), json!(86_401)] {
            assert_eq!(
                refusal::<AwaitPrompt>(&json!({"id": "q1", "wait": wait})),
                "wait must be between 1 and 86400 seconds"
            );
        }
    }

    #[test]
    fn the_schema_and_the_description_say_what_an_agent_must_know() {
        let schema = schema::<AwaitPrompt>();
        assert_eq!(schema["required"], json!(["id", "wait"]));
        assert_eq!(schema["additionalProperties"], json!(false));
        let wait = &schema["properties"]["wait"];
        assert_eq!(
            (&wait["minimum"], &wait["maximum"]),
            (&json!(1), &json!(86_400))
        );
        for part in [
            "straight away",
            "no call has waited for 30 seconds",
            "given once",
        ] {
            assert!(AwaitPrompt::DESCRIPTION.contains(part), "{part}");
        }
    }
}
