//! `send-keys`: types text and keys into a pane.

use crate::tools::{Hints, ReplyKind};
use flummux_protocol::{AgentRequest, KeyInput};
use rmcp::schemars::JsonSchema;
use serde::Deserialize;

/// Where to type, and what.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {
    /// The pane to type into, by its id, like "%3". Defaults to the pane this
    /// agent runs in.
    target: Option<String>,
    /// What to type, in order. Each item is either {"text": "..."}, typed
    /// exactly as given, or {"key": "..."}, one key by its name. The whole
    /// list is typed at once or not at all, and it must type something.
    keys: Vec<Item>,
}

/// One thing to type: an object with exactly one property.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "lowercase")]
enum Item {
    /// Literal text, typed exactly as given. It is never read as a key name,
    /// so {"text": "Enter"} types the five letters. Control characters and
    /// escape sequences in it are typed as they are, and it is not wrapped as
    /// a bracketed paste.
    Text(String),
    /// One key, by its tmux send-keys name: `Enter`, `Tab`, `Escape`,
    /// `BSpace`, `Space`, `Up`, `Down`, `Left`, `Right`, `Home`, `End`,
    /// `PageUp`, `PageDown`, `F1` to `F12`, a character, or one with modifiers
    /// such as `C-c`, `M-x` or `S-Up`. It is sent as the bytes a terminal sends for
    /// that key in the pane's current modes. An unknown name is an error and
    /// nothing is typed.
    Key(String),
}

target_params!(Params => Pane);

target_tool!(
    SendKeys,
    "send-keys",
    Params,
    concat!(
        "Types into a flummux pane, as a person at its keyboard would. Each item of keys is \
            either {\"text\": \"...\"}, typed exactly as given (control characters and escape \
            sequences included, never read as key names, and not wrapped as a bracketed \
            paste), or {\"key\": \"Enter\"}, one key by its tmux name. Typing into a shell \
            runs commands as the user. By default ([agents] input = \"own-panes\") an agent \
            may type only into panes it created, and a refusal names the setting. ",
        missing_target!(pane),
        "The list is typed whole or not at all: a pane whose input is backed up is busy and \
            nothing is typed, and the call can be retried. Returns {\"output_at\": N}: the pane's \
            output cursor when the keys were queued, or null when you may not read the pane \
            (kind pane.read). Pass it to wait-for-output as after to \
            read what they made the pane print, even before the wait started, from the latest \
            64 KiB the server keeps.",
    ),
    reply: ReplyKind::Typed,
    hints: Hints::DESTROYS,
    |target, params| {
        Ok(AgentRequest::SendKeys {
            pane: target,
            keys: params
                .keys
                .into_iter()
                .map(|item| match item {
                    Item::Text(text) => KeyInput::Text(text),
                    Item::Key(key) => KeyInput::Key(key),
                })
                .collect(),
        })
    }
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::route;
    use crate::tools::test_support::{assert_invalid, finished, request};
    use flummux_protocol::AgentReply;
    use serde_json::{Value, json};

    #[test]
    fn items_keep_their_order_and_their_kind() {
        let args = json!({
            "target": "%2",
            "keys": [{"text": "Enter"}, {"key": "Enter"}, {"text": "\u{3}"}],
        });
        assert_eq!(
            request::<SendKeys>(&args),
            AgentRequest::SendKeys {
                pane: Some(2),
                keys: vec![
                    KeyInput::Text("Enter".into()),
                    KeyInput::Key("Enter".into()),
                    KeyInput::Text("\u{3}".into()),
                ],
            }
        );
        assert_eq!(
            request::<SendKeys>(&json!({"keys": [{"key": "C-c"}]})),
            AgentRequest::SendKeys {
                pane: None,
                keys: vec![KeyInput::Key("C-c".into())],
            }
        );
    }

    #[test]
    fn a_bare_string_or_an_ambiguous_item_is_invalid() {
        assert_invalid::<SendKeys>(&[
            json!({"keys": ["ls"]}),
            json!({"keys": [{"text": "a", "key": "b"}]}),
            json!({"keys": [{}]}),
            json!({"keys": [{"txt": "a"}]}),
            json!({"keys": [{"key": 3}]}),
            json!({}),
            json!({"keys": [], "target": "@1"}),
            json!({"keys": [], "focus": true}),
        ]);
    }

    #[test]
    fn typing_returns_the_output_cursor() {
        let enter = json!({"keys": [{"key": "Enter"}]});
        assert_eq!(
            finished::<SendKeys>(
                &enter,
                AgentReply::Typed {
                    output_at: Some(42)
                }
            ),
            Ok(json!({"output_at": 42}))
        );
        assert_eq!(
            finished::<SendKeys>(&enter, AgentReply::Typed { output_at: None }),
            Ok(json!({"output_at": null}))
        );
    }

    #[test]
    fn the_schema_tells_text_from_keys() {
        let tool = route::<SendKeys>().tool;
        assert_eq!(tool.name, "send-keys");
        let schema = Value::Object((*tool.input_schema).clone());
        assert_eq!(schema["additionalProperties"], json!(false));
        let mut properties: Vec<&String> =
            schema["properties"].as_object().unwrap().keys().collect();
        properties.sort();
        assert_eq!(properties, ["keys", "target"]);
        assert_eq!(schema["required"], json!(["keys"]));

        let item = schema["$defs"]["Item"].clone();
        let variants = item["oneOf"].as_array().unwrap();
        assert_eq!(variants.len(), 2);
        for (variant, name, phrase) in [
            (&variants[0], "text", "never read as a key name"),
            (&variants[1], "key", "tmux send-keys name"),
        ] {
            assert_eq!(variant["type"], json!("object"), "{variant}");
            assert_eq!(variant["required"], json!([name]), "{variant}");
            assert_eq!(variant["additionalProperties"], json!(false), "{variant}");
            assert!(variant.to_string().contains(phrase), "{variant}");
        }

        let description = tool.description.as_deref().unwrap();
        for part in [
            "own-panes",
            "control characters",
            "bracketed paste",
            "{\"output_at\": N}",
            "wait-for-output as after",
            "null when you may not read the pane",
        ] {
            assert!(description.contains(part), "{description}");
        }
    }
}
