//! Connecting to the server, starting it first when it is not running.

use std::io;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, bail};
use flummux_protocol::SocketPaths;
use tokio::net::UnixStream;
use tokio::time::{Instant, sleep};

/// How often to retry while a freshly started server comes up.
const RETRY_EVERY: Duration = Duration::from_millis(10);
/// How long to wait for it before giving up.
const START_TIMEOUT: Duration = Duration::from_secs(5);

/// Connects to the server called `name`, starting one if none is running.
///
/// # Errors
///
/// Fails if the server cannot be started, or does not accept connections
/// within five seconds; the message points at its log file.
pub(crate) async fn connect_or_start(
    paths: &SocketPaths,
    name: &str,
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
    start_server(name)?;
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

/// Starts `flummux server` in the background. The server makes itself a
/// session leader, so it outlives this process and its terminal; the handle
/// is dropped on purpose, as nobody here waits for the server.
fn start_server(name: &str) -> anyhow::Result<()> {
    let exe = std::env::current_exe().context("cannot find the flummux executable")?;
    Command::new(exe)
        .args(["-L", name, "server"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("cannot start the server")?;
    Ok(())
}
