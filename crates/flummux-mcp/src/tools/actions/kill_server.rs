//! `kill-server`: stops the server.

argless_tool!(
    KillServer,
    "kill-server",
    "Stops the flummux server: every session closes and every pane's program is hung up. The \
        call answers, then the connection ends. Kind server.kill: denied by default; the person's \
        [agents] policy must allow it, or list it in `request` to be asked first each time.",
    reply: Done,
    hints: DESTROYS,
    request: flummux_protocol::AgentRequest::KillServer,
);
