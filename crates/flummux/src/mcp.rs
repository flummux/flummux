//! `flummux mcp`: the process side of the MCP bridge. Stdout belongs to MCP;
//! logs and errors go to stderr.

use std::process::ExitCode;

use flummux_mcp::Options;
use flummux_server::ConfigLoader;
use tokio::runtime::Runtime;

use crate::server::{PANE_VAR, Server};
use crate::{logging, run_then_abandon};

/// Connects to `server`, started with `config` if it is not running and may
/// be, greets it and serves MCP on stdin and stdout until the agent host
/// closes them.
///
/// # Errors
///
/// Fails when the server cannot be reached, speaks another protocol version,
/// refuses the agent or goes away.
pub(crate) fn run(server: &Server, config: &ConfigLoader) -> anyhow::Result<ExitCode> {
    let _ = logging::init_stderr_logging("warn");
    let origin_pane = server.pane(std::env::var_os(PANE_VAR).as_deref())?;
    run_then_abandon(Runtime::new()?, async {
        let stream = server.connect(Some(config)).await?;
        let options = Options { origin_pane };
        flummux_mcp::serve(stream, tokio::io::stdin(), tokio::io::stdout(), options).await?;
        Ok(ExitCode::SUCCESS)
    })
}
