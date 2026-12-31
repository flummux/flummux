//! `prompt-user`: asks the person a question and waits for the answer.

use super::{PROMPT_MS, seconds_to_wait};
use crate::tools::seconds::millis;
use crate::tools::{InvalidParams, ReplyKind, Tool};
use flummux_protocol::{AgentRequest, MAX_PROMPT_OPTIONS, PromptOption};
use rmcp::schemars::JsonSchema;
use serde::Deserialize;

/// The `prompt-user` tool.
pub(crate) struct PromptUser;

/// What to ask, and how it may be answered.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {
    /// Your name for the question, for `await-prompt` and `withdraw-prompt`: 1 to 64 bytes, with
    /// no control, bidirectional or zero-width character. Use a new one for
    /// every question and never one used before.
    id: String,
    /// A line shown over the text, at most 64 characters.
    title: Option<String>,
    /// The question, 1 to 2,000 characters. Line breaks are kept.
    text: String,
    /// What the person can choose from: 1 to 9 options, numbered in this
    /// order. Without it the person types an answer.
    #[schemars(length(min = 1, max = MAX_PROMPT_OPTIONS))]
    options: Option<Vec<Choice>>,
    /// Whether the person may choose several options. Needs `options`.
    /// Defaults to false.
    #[serde(default)]
    multiple: bool,
    /// Whether the person may also type an answer. Without `options` they
    /// always can. Defaults to false.
    #[serde(default)]
    allow_text: bool,
    /// Seconds until the question goes away unanswered, counted from when it
    /// first shows: 1 to 86400, fractions allowed. Without it there is no
    /// limit.
    #[schemars(range(min = 1, max = 86_400))]
    timeout: Option<f64>,
    /// Seconds this call waits before it returns `pending` and leaves the
    /// question open for `await-prompt`, counted from the call: 1 to 86400,
    /// fractions allowed. Without it the call waits until the question ends.
    #[schemars(range(min = 1, max = 86_400))]
    wait: Option<f64>,
}

/// One option of a question.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
struct Choice {
    /// What the option is called, 1 to 100 characters on one line.
    label: String,
    /// What is said under the label, at most 500 characters. Line breaks are
    /// kept.
    description: Option<String>,
}

impl Tool for PromptUser {
    const NAME: &'static str = "prompt-user";
    const DESCRIPTION: &'static str = "Asks the person a question in a box over their flummux \
        panes, on the attached terminal used most recently, and returns their answer. The call \
        stays pending until the person answers or the question ends otherwise, which can take \
        as long as they like; make other calls meanwhile, as it blocks none. If the person can \
        see the pane you run in, no box shows and the call returns at once with reason \
        `pane-visible`: ask the question in your own session instead. If your host ends \
        long calls or moves them to the background, set `wait`: a question still open after \
        that many seconds makes the call return {\"result\": \"pending\"}. The question stays, so \
        call `await-prompt` with its `id` straight away, and again after every `pending`: a \
        question for which no call has waited for 30 seconds is taken down. `timeout` ends the \
        question itself instead. Ask only what you need the person to decide: the box takes their \
        keys. Always use a new `id` for every question and never reuse one: an id given to \
        `withdraw-prompt` may be remembered, even if its question had already ended, and the next \
        question with that id ends `withdrawn` without showing. Returns {\"result\": \
        \"answered\", \"chosen\": [0, 2], \"text\": null}, where `chosen` holds the indexes of \
        the chosen options, counted from 0, and `text` is what the person typed or null (with \
        `multiple` both can be set), or {\"result\": \"unanswered\", \"reason\": ...} with one of \
        these reasons. `dismissed`: the person closed it; do not ask again unless they want you \
        to. `timeout`: its time ran out. `withdrawn`: you took it back. `client-gone`: the \
        terminal it was on detached. `no-client`: no terminal is attached. `cannot-show`: a part \
        is over its limit or the terminal is too small; nothing is ever cut. `too-many`: you \
        have 4 unfinished questions already. `pane-visible`: the person can see the pane you \
        run in, also if they came to it while the question waited its turn or was up; ask \
        there, as you would without this tool, since the question will not show later. One question \
        shows at a time on a terminal and the others wait their turn. After a question that \
        showed and was not answered, the next one on that terminal shows only 5 seconds later, \
        whoever asks it. `timeout` counts only from when the question shows, not from the call. \
        The box names you and the pane you run in, so the person knows who asks. Kind \
        client.prompt: denied by default; the person's [agents] policy must allow it, or list it \
        in `request` to be asked first each time. A refusal is an error that starts with \
        `client.prompt denied: `.";
    const REPLY: ReplyKind = ReplyKind::Prompted;
    const INVALID_IS_TOOL_ERROR: bool = true;
    type Params = Params;

    fn request(params: Params) -> Result<AgentRequest, InvalidParams> {
        let count = params.options.as_ref().map(Vec::len);
        if let Some(count) = count.filter(|count| !(1..=MAX_PROMPT_OPTIONS).contains(count)) {
            return Err(InvalidParams(format!(
                "options must hold 1 to {MAX_PROMPT_OPTIONS} options, not {count}"
            )));
        }
        if params.multiple && count.is_none() {
            return Err(InvalidParams("multiple needs options".to_owned()));
        }
        let timeout_ms = params
            .timeout
            .map(|seconds| millis("timeout", seconds, &PROMPT_MS))
            .transpose()?;
        let option = |choice: Choice| PromptOption {
            label: choice.label,
            description: choice.description,
        };
        let options = params.options.unwrap_or_default();
        Ok(AgentRequest::PromptUser {
            id: params.id,
            title: params.title,
            text: params.text,
            options: options.into_iter().map(option).collect(),
            multiple: params.multiple,
            allow_text: params.allow_text,
            timeout_ms: timeout_ms.map(u64::from),
            wait_ms: params.wait.map(seconds_to_wait).transpose()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::test_support::{assert_invalid, prepare, refusal, request, schema};
    use flummux_protocol::{MAX_PROMPT_ID, PROMPT_MS_RANGE};
    use serde_json::{Value, json};

    #[test]
    fn a_question_needs_only_an_id_and_a_text() {
        assert_eq!(
            request::<PromptUser>(&json!({"id": "q1", "text": "Why?"})),
            AgentRequest::PromptUser {
                id: "q1".into(),
                title: None,
                text: "Why?".into(),
                options: Vec::new(),
                multiple: false,
                allow_text: false,
                timeout_ms: None,
                wait_ms: None,
            }
        );
    }

    #[test]
    fn every_field_maps_and_line_breaks_are_kept() {
        let args = json!({
            "id": "q1",
            "title": "Deploy",
            "text": "Where\nto?",
            "options": [{"label": "a", "description": "one\ntwo"}, {"label": "b"}],
            "multiple": true,
            "allow_text": true,
            "timeout": 1.5,
            "wait": 2.25,
        });
        let option = |label: &str, description: Option<&str>| PromptOption {
            label: label.into(),
            description: description.map(Into::into),
        };
        assert_eq!(
            request::<PromptUser>(&args),
            AgentRequest::PromptUser {
                id: "q1".into(),
                title: Some("Deploy".into()),
                text: "Where\nto?".into(),
                options: vec![option("a", Some("one\ntwo")), option("b", None)],
                multiple: true,
                allow_text: true,
                timeout_ms: Some(1_500),
                wait_ms: Some(2_250),
            }
        );
    }

    #[test]
    fn text_over_a_limit_or_with_hidden_characters_is_left_to_the_server() {
        let long = "x\u{7}".repeat(2_000);
        let args = json!({
            "id": "q",
            "title": long,
            "text": long,
            "options": [{"label": long, "description": long}],
        });
        assert!(prepare::<PromptUser>(&args).is_ok());
    }

    #[test]
    fn options_are_one_to_nine_and_multiple_needs_them() {
        let asks = |more: Value| {
            let mut args = json!({"id": "q", "text": "t"});
            for (field, value) in more.as_object().unwrap() {
                args[field] = value.clone();
            }
            args
        };
        let options = |count| vec![json!({"label": "a"}); count];
        assert!(prepare::<PromptUser>(&asks(json!({"options": options(9)}))).is_ok());
        for count in [0, 10] {
            assert_eq!(
                refusal::<PromptUser>(&asks(json!({ "options": options(count) }))),
                format!("options must hold 1 to 9 options, not {count}")
            );
        }
        assert_eq!(
            refusal::<PromptUser>(&asks(json!({"multiple": true}))),
            "multiple needs options"
        );
    }

    #[test]
    fn a_timeout_and_a_wait_are_one_second_to_a_day() {
        let both =
            |seconds: &Value| json!({"id": "q", "text": "t", "timeout": seconds, "wait": seconds});
        for (seconds, ms) in [(json!(1), 1_000), (json!(86_400), 86_400_000)] {
            let AgentRequest::PromptUser {
                timeout_ms,
                wait_ms,
                ..
            } = request::<PromptUser>(&both(&seconds))
            else {
                panic!("another request");
            };
            assert_eq!((timeout_ms, wait_ms), (Some(ms), Some(ms)));
        }
        for seconds in [json!(0), json!(0.5), json!(86_401), json!(-1), json!(1e300)] {
            for field in ["timeout", "wait"] {
                let mut args = json!({"id": "q", "text": "t"});
                args[field] = seconds.clone();
                assert_eq!(
                    refusal::<PromptUser>(&args),
                    format!("{field} must be between 1 and 86400 seconds")
                );
            }
        }
    }

    #[test]
    fn unknown_and_missing_fields_are_refused() {
        assert_invalid::<PromptUser>(&[
            json!({"id": "q", "text": "t", "question": "t"}),
            json!({"id": "q", "text": "t", "options": [{"label": "a", "value": 1}]}),
            json!({"id": "q", "text": "t", "options": [{"description": "a"}]}),
            json!({"id": "q"}),
            json!({"text": "t"}),
        ]);
    }

    #[test]
    fn the_numbers_the_tool_quotes_are_the_servers() {
        assert_eq!(u64::from(*PROMPT_MS.start()), *PROMPT_MS_RANGE.start());
        assert_eq!(u64::from(*PROMPT_MS.end()), *PROMPT_MS_RANGE.end());
        let schema = schema::<PromptUser>();
        assert_eq!(schema["required"], json!(["id", "text"]));
        assert_eq!(schema["additionalProperties"], json!(false));
        let properties = &schema["properties"];
        assert_eq!(MAX_PROMPT_ID, 64);
        let id = properties["id"]["description"].as_str().unwrap();
        assert!(id.contains("1 to 64 bytes"), "{id}");
        let (timeout, options) = (&properties["timeout"], &properties["options"]);
        for seconds in [timeout, &properties["wait"]] {
            assert_eq!(
                (&seconds["minimum"], &seconds["maximum"]),
                (&json!(1), &json!(86_400))
            );
        }
        assert_eq!(
            (&options["minItems"], &options["maxItems"]),
            (&json!(1), &json!(MAX_PROMPT_OPTIONS))
        );
    }

    #[test]
    fn the_description_says_what_an_agent_must_know() {
        for part in [
            "use a new `id` for every question and never reuse one",
            "even if its question had already ended",
            "stays pending until the person answers",
            "only 5 seconds later",
            "counts only from when the question shows",
            "client.prompt: denied by default",
            "call `await-prompt` with its `id` straight away",
            "no call has waited for 30 seconds",
            "no box shows and the call returns at once with reason `pane-visible`",
            "ask the question in your own session instead",
        ] {
            let says = PromptUser::DESCRIPTION;
            assert!(says.contains(part), "{part}: {says}");
        }
    }
}
