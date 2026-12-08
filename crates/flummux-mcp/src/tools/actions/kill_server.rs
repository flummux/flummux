//! `kill-server`: stops the server.

use crate::tools::{Hints, InvalidParams, ReplyKind, Tool};
use flummux_protocol::AgentRequest;
use rmcp::schemars::JsonSchema;
use serde::Deserialize;

/// The `kill-server` tool.
pub(crate) struct KillServer;

/// `kill-server` takes nothing.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {}

impl Tool for KillServer {
    const NAME: &'static str = "kill-server";
    const DESCRIPTION: &'static str = "Stops the flummux server: every session closes and every \
        pane's program is hung up. The call answers, then the connection ends. Kind server.kill: \
        denied by default; the person's [agents] policy must allow it, or list it in `request` to be \
        asked first each time.";
    const REPLY: ReplyKind = ReplyKind::Done;
    const HINTS: Hints = Hints::DESTROYS;
    type Params = Params;

    fn request(_params: Params) -> Result<AgentRequest, InvalidParams> {
        Ok(AgentRequest::KillServer)
    }
}
