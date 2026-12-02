//! Connecting to the server, starting it first when it is not running.

use std::io::{self, Write};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, bail};
use flummux_config::ConfigSource;
use flummux_protocol::SocketPaths;
use flummux_server::load_server_config;
use tokio::net::UnixStream;
use tokio::time::{Instant, sleep};

use crate::config::{explicit_arg, shell_env};

/// How often to retry while a freshly started server comes up.
const RETRY_EVERY: Duration = Duration::from_millis(10);
/// How long to wait for it before giving up.
const START_TIMEOUT: Duration = Duration::from_secs(5);

/// Connects to the server called `name`, starting one if none is running.
///
/// Before starting one it checks the config file `config` names, printing
/// what the file warns about to stderr. A running server is used as it is and
/// `config` is ignored.
///
/// # Errors
///
/// Fails with the config file's problem if it is invalid, or if the server
/// cannot be started, or does not accept connections
/// within five seconds; the message points at its log file.
pub(crate) async fn connect_or_start(
    paths: &SocketPaths,
    name: &str,
    config: Option<&ConfigSource>,
) -> anyhow::Result<UnixStream> {
    match UnixStream::connect(&paths.socket).await {
        Ok(stream) => return Ok(stream),
        // No socket, or one nobody is listening on any more.
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) => {}
        Err(e) => return Err(e).context("cannot connect to the server"),
    }
    check_config(config)?;
    start_server(name, config)?;
    let deadline = Instant::now() + START_TIMEOUT;
    loop {
        match UnixStream::connect(&paths.socket).await {
            Ok(stream) => return Ok(stream),
            Err(_) if Instant::now() < deadline => sleep(RETRY_EVERY).await,
            Err(e) => bail!(
                "the server did not start ({e}); see {} for details",
                paths.log.display()
            ),
        }
    }
}

/// Refuses a config file the server would refuse, and prints its warnings.
fn check_config(config: Option<&ConfigSource>) -> anyhow::Result<()> {
    let Some(source) = config else {
        return Ok(());
    };
    let loaded = load_server_config(source, shell_env().as_deref()).map_err(anyhow::Error::msg)?;
    for warning in loaded.warnings() {
        let _ = writeln!(io::stderr(), "flummux: warning: {warning}");
    }
    Ok(())
}

/// Starts `flummux server` in the background. The server makes itself a
/// session leader, so it outlives this process and its terminal; the handle
/// is dropped on purpose, as nobody here waits for the server.
fn start_server(name: &str, config: Option<&ConfigSource>) -> anyhow::Result<()> {
    let exe = std::env::current_exe().context("cannot find the flummux executable")?;
    let mut command = Command::new(exe);
    command.args(["-L", name]);
    if let Some(path) = explicit_arg(config) {
        command.arg("-f").arg(path);
    }
    command
        .arg("server")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("cannot start the server")?;
    Ok(())
}
