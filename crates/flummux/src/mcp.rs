//! `flummux mcp`: the process side of the MCP bridge. Stdout belongs to MCP;
//! logs and errors go to stderr.

use std::path::Path;
use std::process::ExitCode;

use flummux_mcp::Options;
use flummux_protocol::SERVER_VAR;
use tokio::runtime::Runtime;

use crate::command::{self, PANE_VAR};
use crate::{Setup, autostart, greeting, logging, run_then_abandon};

/// Finds or starts the server, greets it and serves MCP on stdin and stdout
/// until the agent host closes them.
///
/// # Errors
///
/// Fails when the server cannot be reached, speaks another protocol version,
/// refuses the agent or goes away.
pub(crate) fn run(socket_name: Option<&str>, config: Option<&Path>) -> anyhow::Result<ExitCode> {
    let _ = logging::init_stderr_logging("warn");
    let server_var = std::env::var_os(SERVER_VAR);
    let pane_var = std::env::var_os(PANE_VAR);
    let command::Target {
        socket,
        pane: origin_pane,
        own_server,
    } = command::target(socket_name, server_var.as_deref(), pane_var.as_deref())?;
    let setup = if own_server {
        None
    } else {
        Some(Setup::new(socket_name.map(str::to_owned), config)?)
    };
    run_then_abandon(Runtime::new()?, async {
        let stream = greeting::connect_and_greet(&socket, || async {
            match &setup {
                None => command::connect(&socket).await,
                Some(Setup {
                    name,
                    paths,
                    config,
                }) => autostart::connect_or_start(paths, name, config).await,
            }
        })
        .await?;
        let options = Options { origin_pane };
        flummux_mcp::serve(stream, tokio::io::stdin(), tokio::io::stdout(), options).await?;
        Ok(ExitCode::SUCCESS)
    })
}
