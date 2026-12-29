//! Starting a server that is not running, and connecting to it.

use std::fmt::Display;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::Duration;

use anyhow::{Context, anyhow};
use flummux_config::ConfigSource;
use flummux_protocol::{SERVER_VAR, SocketPaths, ensure_private_dir};
use flummux_server::ConfigLoader;
use rustix::io::Errno;
use tokio::net::UnixStream;
use tokio::time::{Instant, sleep};

use crate::server::{NamedServer, PANE_VAR};

/// How often to retry while a freshly started server comes up.
const RETRY_EVERY: Duration = Duration::from_millis(10);
/// How long to wait for one before giving up, over all starts. Longer than the
/// two seconds a server that is stopping may hold its name.
const START_TIMEOUT: Duration = Duration::from_secs(5);
/// The least time between two starts.
const RESTART_EVERY: Duration = Duration::from_millis(100);

/// Starts `server`, which the caller has found not to be running, and
/// connects to it.
///
/// Before starting it, checks the config file `config` leads to, printing
/// what the file warns about to stderr, and the socket directory. While a
/// server that is stopping still holds the name, the one started here cannot
/// have it, and is started again until it can.
///
/// # Errors
///
/// Fails with the config file's problem if it is invalid, or the socket
/// directory's if it cannot be made or others could use it, or if the server
/// cannot be started, is seen to end in failure (reported at once), or does
/// not accept connections within five seconds. The message for the last two
/// points at its log file.
pub(crate) async fn start(
    server: &NamedServer,
    config: &ConfigLoader,
) -> anyhow::Result<UnixStream> {
    let NamedServer { name, paths } = server;
    check_config(config)?;
    ensure_private_dir(&paths.dir, rustix::process::getuid().as_raw())?;
    start_until_connected(paths, START_TIMEOUT, || start_server(name, config)).await
}

/// Starts a server with `start` and connects to the first server that
/// answers, whoever started it, giving up `timeout` after the first start.
///
/// A server that ends with success is not serving: it found its name taken,
/// perhaps by one that is stopping, or has already finished. So another is
/// started.
///
/// # Errors
///
/// Fails at once if `start` does or a server it started is seen to end in
/// failure, and at the deadline if nobody has answered.
async fn start_until_connected(
    paths: &SocketPaths,
    timeout: Duration,
    mut start: impl FnMut() -> anyhow::Result<Child>,
) -> anyhow::Result<UnixStream> {
    let deadline = Instant::now() + timeout;
    let mut server = start()?;
    let mut started = Instant::now();
    loop {
        // Read before connecting, acted on after: a server that ended is
        // reported only if nobody else's answers since.
        let ended = how_it_ended(&mut server)?;
        let refused = match UnixStream::connect(&paths.socket).await {
            Ok(stream) => return Ok(stream),
            Err(err) => err,
        };
        match ended {
            Some(status) if !status.success() => return Err(did_not_start(&status, paths)),
            _ if Instant::now() >= deadline => return Err(did_not_start(&refused, paths)),
            // Another server holds the name: one that is stopping, or one
            // that is about to listen.
            Some(_) if started.elapsed() >= RESTART_EVERY => {
                server = start()?;
                started = Instant::now();
            }
            _ => {}
        }
        sleep(RETRY_EVERY).await;
    }
}

/// The exit status of `server`, or `None` while it runs.
///
/// Where SIGCHLD is ignored, which a process inherits from the one that
/// started it, the kernel may reap the server and drop its status. That
/// counts as success: a failure cannot be told from a name that is taken.
fn how_it_ended(server: &mut Child) -> anyhow::Result<Option<ExitStatus>> {
    match server.try_wait() {
        Err(err) if Errno::from_io_error(&err) == Some(Errno::CHILD) => {
            Ok(Some(ExitStatus::default()))
        }
        status => status.context("cannot tell whether the server is running"),
    }
}

/// The error for a server that did not start because of `why`.
fn did_not_start(why: &impl Display, paths: &SocketPaths) -> anyhow::Error {
    anyhow!(
        "the server did not start ({why}); see {} for details",
        paths.log.display()
    )
}

/// Refuses a config file the server would refuse, and prints its warnings.
fn check_config(config: &ConfigLoader) -> anyhow::Result<()> {
    let loaded = config.load()?;
    for warning in loaded.config.warnings() {
        crate::command::print_warning(&warning);
    }
    Ok(())
}

/// Starts `flummux server` in the background. The server makes itself a
/// session leader, so it outlives this process and its terminal. The handle
/// tells how the start went, and holds the pipe that tells the server it is
/// still needed: once that closes, the server ends unless somebody has
/// connected to it. Keep the handle until the start is over.
fn start_server(name: &str, config: &ConfigLoader) -> anyhow::Result<Child> {
    server_command(name, config)?
        .spawn()
        .context("cannot start the server")
}

/// The command that runs the server called `name` with the config file
/// `config` was given, connected to this process by its stdin alone. It does
/// not pass on the variables that name the pane this process runs in, which
/// is no pane of that server.
fn server_command(name: &str, config: &ConfigLoader) -> anyhow::Result<Command> {
    let exe = std::env::current_exe().context("cannot find the flummux executable")?;
    let mut command = Command::new(exe);
    command.args(["-L", name]);
    if let Some(ConfigSource::Explicit(path)) = &config.source {
        command.arg("-f").arg(path);
    }
    command
        .args(["server", "--starter-on-stdin"])
        .env_remove(SERVER_VAR)
        .env_remove(PANE_VAR)
        // Closed when the handle is dropped, so with the start over: a server
        // that nobody has connected to by then ends, and one that takes the
        // name only then does not serve.
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Ok(command)
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::os::unix::net::UnixListener;

    use flummux_protocol::resolve;
    use rustix::process::{Pid, WaitOptions, waitpid};
    use tempfile::TempDir;

    use super::*;

    /// The paths of a server that is not running, in a directory of its own.
    fn paths() -> (TempDir, SocketPaths) {
        let dir = tempfile::Builder::new()
            .prefix("fxa")
            .tempdir_in("/tmp")
            .expect("create a temporary directory");
        let uid = rustix::process::getuid().as_raw();
        let paths = resolve("s", Some(dir.path().as_os_str()), None, uid).expect("a valid name");
        ensure_private_dir(&paths.dir, uid).expect("create the socket directory");
        (dir, paths)
    }

    /// A process that has run the shell script `script` to its end.
    fn ended(script: &str) -> anyhow::Result<Child> {
        let mut child = Command::new("/bin/sh").args(["-c", script]).spawn()?;
        child.wait()?;
        Ok(child)
    }

    /// A process that has ended and whose status is gone, as when the kernel
    /// reaps it because SIGCHLD is ignored.
    fn ended_unseen() -> anyhow::Result<Child> {
        let child = Command::new("/bin/sh").args(["-c", "exit 0"]).spawn()?;
        waitpid(Some(Pid::from_child(&child)), WaitOptions::empty())?;
        Ok(child)
    }

    /// A process that runs until its handle is dropped.
    fn running() -> anyhow::Result<Child> {
        let child = Command::new("/bin/cat").stdin(Stdio::piped()).spawn()?;
        Ok(child)
    }

    /// How many starts it takes to connect when every server started is a
    /// `child` and somebody else's server listens from the `listens_at`th
    /// start on.
    async fn starts_to_connect(
        listens_at: usize,
        child: impl Fn() -> anyhow::Result<Child>,
    ) -> usize {
        let (_dir, paths) = paths();
        let mut starts = 0;
        let mut listeners = Vec::new();
        let connected = start_until_connected(&paths, START_TIMEOUT, || {
            starts += 1;
            if starts == listens_at {
                listeners.push(UnixListener::bind(&paths.socket)?);
            }
            child()
        })
        .await;
        connected.expect("connects");
        starts
    }

    /// The error when every server started is a `child` and nobody ever
    /// listens, with the log's path as `LOG`, and how many were started.
    async fn fails(
        timeout: Duration,
        child: impl Fn() -> anyhow::Result<Child>,
    ) -> (String, usize) {
        let (_dir, paths) = paths();
        let mut starts = 0;
        let result = start_until_connected(&paths, timeout, || {
            starts += 1;
            child()
        })
        .await;
        let err = result.expect_err("nobody listens").to_string();
        let log = paths.log.display().to_string();
        (err.replace(&log, "LOG"), starts)
    }

    #[test]
    fn a_started_server_gets_no_variables_of_the_pane_it_was_started_in() {
        let command = server_command("work", &ConfigLoader::default()).expect("a command");
        let changed: Vec<_> = command.get_envs().collect();
        let removed = ["FLUMMUX", "FLUMMUX_PANE"].map(|name| (OsStr::new(name), None));
        assert_eq!(changed, removed);
    }

    #[test]
    fn a_started_server_gets_the_name_and_the_config_file() {
        let config = ConfigLoader {
            source: Some(ConfigSource::Explicit("/x.toml".into())),
            ..ConfigLoader::default()
        };
        let command = server_command("work", &config).expect("a command");
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(
            args,
            [
                "-L",
                "work",
                "-f",
                "/x.toml",
                "server",
                "--starter-on-stdin"
            ]
        );
    }

    #[tokio::test]
    async fn a_socket_directory_that_cannot_be_made_is_named() {
        let (dir, _) = paths();
        let missing = dir.path().join("missing");
        let paths = resolve("s", Some(missing.as_os_str()), None, 0).expect("a valid name");
        let server = NamedServer {
            name: "s".to_owned(),
            paths,
        };
        let result = start(&server, &ConfigLoader::default()).await;
        let err = format!("{:#}", result.expect_err("no directory"));
        let why = format!(
            "cannot use the socket directory {}: No such file or directory (os error 2)",
            server.paths.dir.display()
        );
        assert_eq!(err, why);
    }

    #[tokio::test]
    async fn a_server_that_finds_the_name_taken_is_started_again() {
        assert_eq!(starts_to_connect(3, || ended("exit 0")).await, 3);
    }

    #[tokio::test]
    async fn a_server_that_ended_unseen_is_started_again() {
        assert_eq!(starts_to_connect(3, ended_unseen).await, 3);
    }

    #[tokio::test]
    async fn a_server_someone_else_started_is_used() {
        assert_eq!(starts_to_connect(1, || ended("exit 0")).await, 1);
    }

    #[tokio::test]
    async fn a_server_someone_else_started_wins_over_a_failed_start() {
        assert_eq!(starts_to_connect(1, || ended("exit 1")).await, 1);
    }

    #[tokio::test]
    async fn a_server_that_fails_is_reported_at_once() {
        let (err, starts) = fails(START_TIMEOUT, || ended("exit 3")).await;
        assert_eq!(
            err,
            "the server did not start (exit status: 3); see LOG for details"
        );
        assert_eq!(starts, 1);
    }

    #[tokio::test]
    async fn a_server_that_was_killed_is_reported_at_once() {
        let (err, starts) = fails(START_TIMEOUT, || ended("kill -9 $$")).await;
        assert!(err.contains("(signal: 9"), "{err}");
        assert_eq!(starts, 1);
    }

    #[tokio::test]
    async fn a_name_that_stays_held_is_given_up_at_the_deadline() {
        let (err, starts) = fails(RESTART_EVERY * 3, || ended("exit 0")).await;
        assert!(err.contains("No such file or directory"), "{err}");
        assert!((1..=4).contains(&starts), "{starts} starts");
    }

    #[tokio::test]
    async fn a_server_still_coming_up_is_not_started_again() {
        let (err, starts) = fails(RESTART_EVERY * 3, running).await;
        assert!(err.contains("No such file or directory"), "{err}");
        assert_eq!(starts, 1);
    }
}
