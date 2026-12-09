//! `set-buffer`: writes a paste buffer, or renames one.

use crate::tools::{Hints, InvalidParams, ReplyKind, Tool};
use flummux_protocol::AgentRequest;
use rmcp::schemars::JsonSchema;
use serde::Deserialize;

/// The `set-buffer` tool.
pub(crate) struct SetBuffer;

/// Which buffer, and what to write to it or call it.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {
    /// The buffer, by name: 1 to 64 bytes, with no control, bidirectional or
    /// zero-width character. Without it, text is written to a new automatic
    /// buffer (named bufferN by the server), or with append added to the
    /// newest automatic one, and `new_name` renames the newest automatic one.
    name: Option<String>,
    /// The text to write, at most 1,048,576 bytes once written. Empty text
    /// changes nothing. Not with `new_name`.
    text: Option<String>,
    /// Whether to add the text to the end of the buffer instead of replacing
    /// what it holds. Defaults to false.
    #[serde(default)]
    append: bool,
    /// Whether to also send the buffer's whole text to the system clipboard
    /// of the person's terminal: the attached client used most recently, or
    /// the one the person confirms it on when asked. It is an error if none
    /// is attached. Defaults to false.
    #[serde(default)]
    clipboard: bool,
    /// Renames the buffer to this name instead of writing it, replacing any
    /// buffer already called that. Not with text, append or clipboard.
    new_name: Option<String>,
}

impl Tool for SetBuffer {
    const NAME: &'static str = "set-buffer";
    const DESCRIPTION: &'static str = "Writes a flummux paste buffer, as tmux set-buffer does: \
        text replaces what the named buffer holds, or creates it, and with append is added to its \
        end; new_name renames a buffer instead. Returns {\"name\": ..., \"clipboard\": ...}: \
        the buffer written (null when the text was empty and nothing changed) and whether its \
        text was queued for the system clipboard. Kind buffer.write: allowed on buffers this agent wrote \
        and on a new buffer it names, denied otherwise by default. So name the buffer: without \
        a name the text becomes the next automatic buffer, which a person's paste key types into \
        their shell, and that is denied by default. clipboard is also kind client.clipboard: \
        denied by default, since the system clipboard reaches every program the person runs.";
    const REPLY: ReplyKind = ReplyKind::BufferSet;
    const HINTS: Hints = Hints::DESTROYS;
    type Params = Params;

    fn request(params: Params) -> Result<AgentRequest, InvalidParams> {
        let Params {
            name,
            text,
            append,
            clipboard,
            new_name,
        } = params;
        match (new_name, text) {
            (Some(new_name), None) if !append && !clipboard => {
                Ok(AgentRequest::RenameBuffer { name, new_name })
            }
            (Some(_), _) => Err(InvalidParams(
                "new_name renames a buffer: leave out text, append and clipboard".to_owned(),
            )),
            (None, Some(text)) => Ok(AgentRequest::SetBuffer {
                name,
                text,
                append,
                clipboard,
            }),
            (None, None) => Err(InvalidParams(
                "set-buffer needs text, or new_name to rename a buffer".to_owned(),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::test_support::{assert_invalid, finished, request};
    use flummux_protocol::AgentReply;
    use serde_json::json;

    #[test]
    fn text_writes_a_buffer() {
        assert_eq!(
            request::<SetBuffer>(&json!({"name": "n", "text": "x"})),
            AgentRequest::SetBuffer {
                name: Some("n".into()),
                text: "x".into(),
                append: false,
                clipboard: false,
            }
        );
        assert_eq!(
            request::<SetBuffer>(&json!({"text": "x", "append": true, "clipboard": true})),
            AgentRequest::SetBuffer {
                name: None,
                text: "x".into(),
                append: true,
                clipboard: true,
            }
        );
    }

    #[test]
    fn new_name_renames_a_buffer() {
        assert_eq!(
            request::<SetBuffer>(&json!({"name": "a", "new_name": "b"})),
            AgentRequest::RenameBuffer {
                name: Some("a".into()),
                new_name: "b".into(),
            }
        );
        assert_eq!(
            request::<SetBuffer>(&json!({"new_name": "b"})),
            AgentRequest::RenameBuffer {
                name: None,
                new_name: "b".into(),
            }
        );
    }

    #[test]
    fn new_name_with_text_or_neither_is_invalid() {
        assert_invalid::<SetBuffer>(&[
            json!({"new_name": "b", "text": "x"}),
            json!({"new_name": "b", "append": true}),
            json!({"new_name": "b", "clipboard": true}),
            json!({"name": "n"}),
            json!({}),
            json!({"text": 3}),
            json!({"text": "x", "target": "%1"}),
        ]);
    }

    #[test]
    fn the_reply_names_the_buffer() {
        let unchanged = AgentReply::BufferSet {
            name: None,
            clipboard: false,
        };
        let result = json!({"name": null, "clipboard": false});
        assert_eq!(
            finished::<SetBuffer>(&json!({"text": ""}), unchanged),
            Ok(result)
        );
        let description = SetBuffer::DESCRIPTION;
        for part in ["buffer.write", "client.clipboard", "name"] {
            assert!(description.contains(part), "{description}");
        }
    }
}
