//! `send-keys`: types text and keys into a pane.

use crate::tools::{IdKind, InvalidParams, ReplyKind, Tool};
use flummux_protocol::{AgentRequest, KeyInput};
use rmcp::schemars::JsonSchema;
use serde::Deserialize;

/// The `send-keys` tool.
pub(crate) struct SendKeys;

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
    /// such as C-c, M-x or S-Up. It is sent as the bytes a terminal sends for
    /// that key in the pane's current modes. An unknown name is an error and
    /// nothing is typed.
    Key(String),
}

impl Tool for SendKeys {
    const NAME: &'static str = "send-keys";
    const DESCRIPTION: &'static str = "Types into a flummux pane, as a person at its keyboard \
        would. Each item of keys is either {\"text\": \"...\"}, typed exactly as given (control \
        characters and escape sequences included, never read as key names, and not wrapped as a \
        bracketed paste), or {\"key\": \"Enter\"}, one key by its tmux name. Typing into a shell \
        runs commands as the user. A missing target is the pane this agent runs in. By default \
        ([agents] input = \"own-panes\") an agent may type only into panes it created, and a \
        refusal names the setting. The list is typed whole or not at all: a pane whose input is \
        backed up is busy and nothing is typed. Returns {}.";
    const REPLY: ReplyKind = ReplyKind::Done;
    type Params = Params;

    fn request(params: Params) -> Result<AgentRequest, InvalidParams> {
        Ok(AgentRequest::SendKeys {
            pane: params
                .target
                .as_deref()
                .map(|id| IdKind::Pane.read(id))
                .transpose()?,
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::{prepare, route};
    use flummux_protocol::AgentReply;
    use serde_json::{Value, json};

    fn request(args: &Value) -> AgentRequest {
        match prepare::<SendKeys>(args.as_object().cloned().unwrap()) {
            Ok(prepared) => prepared.request,
            Err(InvalidParams(message)) => panic!("{args} is invalid: {message}"),
        }
    }

    #[test]
    fn items_keep_their_order_and_their_kind() {
        let args = json!({
            "target": "%2",
            "keys": [{"text": "Enter"}, {"key": "Enter"}, {"text": "\u{3}"}],
        });
        assert_eq!(
            request(&args),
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
            request(&json!({"keys": [{"key": "C-c"}]})),
            AgentRequest::SendKeys {
                pane: None,
                keys: vec![KeyInput::Key("C-c".into())],
            }
        );
    }

    #[test]
    fn a_bare_string_or_an_ambiguous_item_is_invalid() {
        let invalid = [
            json!({"keys": ["ls"]}),
            json!({"keys": [{"text": "a", "key": "b"}]}),
            json!({"keys": [{}]}),
            json!({"keys": [{"txt": "a"}]}),
            json!({"keys": [{"key": 3}]}),
            json!({}),
            json!({"keys": [], "target": "@1"}),
            json!({"keys": [], "focus": true}),
        ];
        for args in invalid {
            let arguments = args.as_object().cloned().unwrap();
            assert!(prepare::<SendKeys>(arguments).is_err(), "{args} was valid");
        }
    }

    #[test]
    fn typing_is_done_with_an_empty_result() {
        let prepared = prepare::<SendKeys>(
            json!({"keys": [{"key": "Enter"}]})
                .as_object()
                .cloned()
                .unwrap(),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!((prepared.finish)(AgentReply::Done), Ok(json!({})));
    }

    fn text_of(value: &Value) -> String {
        value.to_string()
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
            assert!(text_of(variant).contains(phrase), "{variant}");
        }

        let description = tool.description.as_deref().unwrap();
        for part in ["own-panes", "control characters", "bracketed paste"] {
            assert!(description.contains(part), "{description}");
        }
    }
}
