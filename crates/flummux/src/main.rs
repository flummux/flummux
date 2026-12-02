//! The `flummux` binary: the command line, and the one place that knows
//! every role (server, terminal client) well enough to start them.
#![forbid(unsafe_code)]

mod autostart;
mod config;
mod logging;

use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, bail};
use clap::{Args, Parser, Subcommand};
use flummux_client::{AttachOutcome, AttachTarget, report_exit};
use flummux_config::ConfigSource;
use flummux_protocol::{
    ClientMessage, DEFAULT_SOCKET_NAME, ServerMessage, Size, SocketPaths, client_handshake,
    ensure_private_dir, from_env, read_message, write_message,
};
use flummux_server::{LoadError, ServeOptions, ServeOutcome, load_server_config, serve};
use tokio::runtime::Runtime;

/// Set inside every pane; its presence means we are already in a session.
const NESTING_VAR: &str = "FLUMMUX";
/// The size a session created without a terminal starts with.
const DETACHED_SIZE: Size = Size { cols: 80, rows: 24 };

/// A terminal multiplexer.
#[derive(Debug, Parser)]
#[command(name = "flummux", version, about)]
struct Cli {
    /// Name of the server to talk to; each name is a separate server.
    #[arg(short = 'L', global = true, default_value = DEFAULT_SOCKET_NAME)]
    socket_name: String,
    /// Config file to read when this starts a server; ignored if one is
    /// already running.
    #[arg(short = 'f', global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Create a session and attach to it (the default).
    #[command(alias = "new")]
    NewSession(NewSession),
    /// Attach to an existing session.
    #[command(aliases = ["attach", "a"])]
    AttachSession {
        /// Session to attach to; the most recent one if absent.
        #[arg(short = 't')]
        target: Option<String>,
    },
    /// Run the server in the foreground. Started automatically when needed.
    #[command(hide = true)]
    Server,
}

#[derive(Debug, Default, Args)]
struct NewSession {
    /// Name for the session.
    #[arg(short = 's')]
    name: Option<String>,
    /// Create the session without attaching to it.
    #[arg(short = 'd')]
    detached: bool,
    /// Command to run instead of the default shell.
    #[arg(last = true)]
    command: Vec<String>,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => code,
        Err(err) => {
            // `writeln!`, not `eprintln!`: if stderr is gone there is nobody
            // left to tell.
            let _ = writeln!(io::stderr(), "flummux: {err:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> anyhow::Result<ExitCode> {
    let paths = from_env(&cli.socket_name)?;
    let name = cli.socket_name;
    let config = config::locate_config(cli.config.as_deref())?;
    match cli
        .command
        .unwrap_or_else(|| Command::NewSession(NewSession::default()))
    {
        Command::Server => run_server(paths, config),
        Command::AttachSession { target } => {
            refuse_nesting()?;
            run_client(
                &paths,
                &name,
                config.as_ref(),
                Action::Attach(AttachTarget::Existing { target }),
            )
        }
        Command::NewSession(new) if new.detached => {
            run_client(&paths, &name, config.as_ref(), Action::CreateDetached(new))
        }
        Command::NewSession(new) => {
            refuse_nesting()?;
            let target = AttachTarget::New {
                name: new.name,
                command: non_empty(new.command),
                cwd: std::env::current_dir().ok(),
            };
            run_client(&paths, &name, config.as_ref(), Action::Attach(target))
        }
    }
}

/// Attaching from inside a pane would draw a session inside itself.
fn refuse_nesting() -> anyhow::Result<()> {
    if std::env::var_os(NESTING_VAR).is_some() {
        bail!("sessions should be nested with care, unset ${NESTING_VAR} to force");
    }
    Ok(())
}

fn non_empty(command: Vec<String>) -> Option<Vec<String>> {
    (!command.is_empty()).then_some(command)
}

/// The server role: detach from the starting terminal, log to the file, serve.
fn run_server(paths: SocketPaths, config: Option<ConfigSource>) -> anyhow::Result<ExitCode> {
    ensure_private_dir(&paths.dir, rustix::process::getuid().as_raw())?;
    logging::init_file_logging(&paths.log, "info").context("cannot open the log file")?;
    // Without its own session the server would die with the terminal that
    // happened to start it. A process that already leads one gets `EPERM`.
    match rustix::process::setsid() {
        Ok(_) | Err(rustix::io::Errno::PERM) => {}
        Err(err) => tracing::warn!(%err, "cannot start a new session"),
    }
    // The server outlives the client that started it, so it must not keep that
    // client's directory in use (it could not be unmounted or removed). Panes
    // get their directory from the client's request, not from here. Skipped for
    // a relative socket path, which would stop resolving.
    if paths.socket.is_absolute()
        && let Err(err) = rustix::process::chdir("/")
    {
        tracing::warn!(%err, "cannot leave the starting directory");
    }
    let options = match server_options(paths, config) {
        Ok(options) => options,
        Err(err) => {
            tracing::error!("{err}");
            return Err(err.into());
        }
    };
    let cwd = std::env::current_dir().unwrap_or_default();
    tracing::info!(pid = std::process::id(), cwd = %cwd.display(), "server starting");
    let outcome = Runtime::new()?.block_on(serve(options))?;
    // Another server already running is the expected result of a start-up
    // race between two clients, not a failure.
    match outcome {
        ServeOutcome::Finished | ServeOutcome::AlreadyRunning => Ok(ExitCode::SUCCESS),
    }
}

/// The server's options with the config file read; a bad file is an error.
fn server_options(
    paths: SocketPaths,
    config: Option<ConfigSource>,
) -> Result<ServeOptions, LoadError> {
    let mut options = ServeOptions::new(paths);
    if let Some(source) = config {
        options.config = load_server_config(&source, options.shell.as_deref())?;
        options.config_source = Some(source);
    }
    Ok(options)
}

/// What a client run does once connected.
enum Action {
    Attach(AttachTarget),
    CreateDetached(NewSession),
}

/// The client role, in either form.
fn run_client(
    paths: &SocketPaths,
    name: &str,
    config: Option<&ConfigSource>,
    action: Action,
) -> anyhow::Result<ExitCode> {
    // Best effort: a client that cannot log should still work. Anything it
    // logs goes to the file, as the terminal belongs to the screen.
    if ensure_private_dir(&paths.dir, rustix::process::getuid().as_raw()).is_ok() {
        let _ = logging::init_file_logging(&paths.log, "warn");
    }
    let runtime = Runtime::new()?;
    let result = runtime.block_on(async {
        let mut stream = autostart::connect_or_start(paths, name, config).await?;
        client_handshake(&mut stream).await?;
        match action {
            Action::Attach(target) => {
                let outcome = flummux_client::attach(stream, target).await?;
                Ok(Some(outcome))
            }
            Action::CreateDetached(new) => create_detached(stream, new).await.map(|()| None),
        }
    });
    // The client's stdin is read on a blocking thread that only ends when a
    // key is pressed. Not waiting for it is what makes detaching immediate.
    runtime.shutdown_background();
    match result? {
        Some(outcome) => {
            report_exit(&outcome)?;
            Ok(exit_code(&outcome))
        }
        None => Ok(ExitCode::SUCCESS),
    }
}

fn exit_code(outcome: &AttachOutcome) -> ExitCode {
    match outcome {
        AttachOutcome::LostServer => ExitCode::FAILURE,
        AttachOutcome::Detached { .. }
        | AttachOutcome::SessionExited { .. }
        | AttachOutcome::ServerExiting => ExitCode::SUCCESS,
    }
}

/// Creates a session without attaching and waits for the server's word that
/// it exists.
async fn create_detached(
    mut stream: tokio::net::UnixStream,
    new: NewSession,
) -> anyhow::Result<()> {
    let request = ClientMessage::NewSession {
        name: new.name,
        command: non_empty(new.command),
        cwd: std::env::current_dir().ok(),
        size: DETACHED_SIZE,
        attach: false,
    };
    write_message(&mut stream, &request).await?;
    match read_message::<_, ServerMessage>(&mut stream).await? {
        Some(ServerMessage::SessionCreated { .. }) => Ok(()),
        Some(ServerMessage::Error { message }) => bail!(message),
        Some(other) => bail!("unexpected reply to the request: {other:?}"),
        None => bail!("the server closed the connection"),
    }
}
