//! `kill-server`: stops the server.

use crate::tools::{Hints, NoArguments};
use flummux_protocol::AgentRequest;

params_tool!(
    KillServer,
    "kill-server",
    NoArguments,
    "Stops the flummux server: every session closes and every pane's program is hung up. The \
        call answers, then the connection ends. Kind server.kill: denied by default; the person's \
        [agents] policy must allow it, or list it in `request` to be asked first each time.",
    hints: Hints::DESTROYS,
    |_params| Ok(AgentRequest::KillServer)
);
