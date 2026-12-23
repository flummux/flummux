//! `delete-buffer`: deletes a paste buffer.

use crate::tools::Hints;
use flummux_protocol::AgentRequest;
use rmcp::schemars::JsonSchema;
use serde::Deserialize;

/// Which buffer.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {
    /// The buffer, by name. Defaults to the newest automatic buffer (named
    /// bufferN by the server).
    name: Option<String>,
}

params_tool!(
    DeleteBuffer,
    "delete-buffer",
    Params,
    "Deletes a flummux paste buffer: the one named, or the \
        newest automatic one. It is an error if there is none. Kind buffer.write: allowed on \
        buffers this agent wrote, denied on others by default, since a buffer can hold what a \
        person copied. Returns {}.",
    hints: Hints::DESTROYS,
    |params| Ok(AgentRequest::DeleteBuffer { name: params.name })
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::test_support::{prepare, request};
    use serde_json::json;

    #[test]
    fn it_deletes_the_named_or_the_newest_buffer() {
        assert_eq!(
            request::<DeleteBuffer>(&json!({"name": "n"})),
            AgentRequest::DeleteBuffer {
                name: Some("n".into()),
            }
        );
        assert_eq!(
            request::<DeleteBuffer>(&json!({})),
            AgentRequest::DeleteBuffer { name: None }
        );
        assert!(prepare::<DeleteBuffer>(&json!({"target": "%1"})).is_err());
    }
}
