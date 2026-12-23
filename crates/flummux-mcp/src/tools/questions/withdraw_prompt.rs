//! `withdraw-prompt`: takes back a question the agent asked.

use flummux_protocol::AgentRequest;
use rmcp::schemars::JsonSchema;
use serde::Deserialize;

/// Which question.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {
    /// The `id` you gave the question in `prompt-user`.
    id: String,
}

params_tool!(
    WithdrawPrompt,
    "withdraw-prompt",
    Params,
    "Takes back a question you asked with `prompt-user`, as \
        when you no longer need the answer: its box goes and the call that waits for it, if one \
        does, returns `unanswered` with reason `withdrawn`. Only your own \
        questions can be taken back. Returns {}, whatever the id. If the question has ended and \
        `await-prompt` has not fetched its result yet, that is dropped. If you have neither an \
        unfinished question nor such a result with that id, the id is remembered, even if its \
        question had ended long before, and the next question with it ends `withdrawn` without \
        showing, so a withdrawal that overtakes its question still works: use a new `id` for \
        every question and never reuse one. The last 32 such ids are remembered. Always allowed: it needs no \
        permission.",
    invalid_is_tool_error: true,
    |params| Ok(AgentRequest::WithdrawPrompt { id: params.id })
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::test_support::{assert_invalid, finished, request};
    use flummux_protocol::AgentReply;
    use serde_json::json;

    #[test]
    fn it_takes_the_id_alone_and_succeeds_with_nothing_to_say() {
        let args = json!({"id": "q1"});
        assert_eq!(
            request::<WithdrawPrompt>(&args),
            AgentRequest::WithdrawPrompt { id: "q1".into() }
        );
        assert_eq!(
            finished::<WithdrawPrompt>(&args, AgentReply::Done),
            Ok(json!({}))
        );
        assert_invalid::<WithdrawPrompt>(&[
            json!({}),
            json!({"id": 1}),
            json!({"id": "q1", "reason": "x"}),
        ]);
    }
}
