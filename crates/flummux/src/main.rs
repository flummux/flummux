//! The `flummux` binary: the command line, and the one place that knows
//! every role (server, terminal client, MCP bridge) well enough to start
//! them.
#![forbid(unsafe_code)]

mod autostart;
mod command;
mod config;
mod greeting;
mod help;
mod logging;
#[cfg(feature = "mcp")]
mod mcp;

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, bail};
use clap::{Args, Parser, Subcommand};
use flummux_client::{AttachOutcome, AttachTarget};
use flummux_protocol::{
    ClientMessage, DEFAULT_SOCKET_NAME, ServerMessage, Size, SocketPaths, ensure_private_dir,
    from_env, read_message, write_message,
};
use flummux_server::{ConfigLoader, ServeOptions, ServeOutcome, serve};
use tokio::runtime::Runtime;

/// Set inside every pane; its presence means we are already in a session.
const NESTING_VAR: &str = command::SERVER_VAR;
/// What `flummux mcp` says in a build without the `mcp` feature.
#[cfg(not(feature = "mcp"))]
const NO_MCP: &str = "this build has no MCP support; rebuild flummux with its default features (or --features mcp) to get it";
/// The size `new -d` sends, which the server ignores for a session it does
/// not attach: that starts at `default-size`.
const DETACHED_SIZE: Size = Size { cols: 80, rows: 24 };
/// What `new -P` prints without `-F`.
const DEFAULT_PRINT_FORMAT: &str = "#{session_name}:";

/// A terminal multiplexer.
#[derive(Debug, Parser)]
#[command(
    name = "flummux",
    bin_name = "flummux",
    version,
    about,
    disable_help_subcommand = true,
    after_help = help::server_commands()
)]
struct Cli {
    /// Server to use, by name; each name is a separate server
    #[arg(short = 'L', value_name = "NAME", global = true)]
    socket_name: Option<String>,
    /// Config file, read only if this starts a server
    #[arg(short = 'f', value_name = "FILE", global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Create a session and attach to it (the default)
    ///
    /// With `-A`, attach to the session that is already there instead.
    #[command(visible_alias = "new", verbatim_doc_comment)]
    NewSession(NewSession),
    /// Attach to an existing session.
    #[command(visible_aliases = ["attach", "a"])]
    AttachSession {
        /// Session to attach to: its name, `=NAME` for a name that starts with
        /// `$` or `=`, or its id `$N`; if absent, the one you created or
        /// attached to last.
        #[arg(short = 't')]
        target: Option<String>,
    },
    /// Run the server in the foreground. Started automatically when needed.
    #[command(hide = true)]
    Server,
    /// Serve flummux's agent tools over MCP on stdin and stdout
    ///
    /// For an agent host to launch. Starts the server if needed. A server that is
    /// already running keeps its own config, `[agents]` policy included: `-f` is
    /// read only when this starts the server. A build without the default `mcp`
    /// feature has no MCP support and refuses this.
    #[command(verbatim_doc_comment)]
    Mcp,
    /// Print this help, or the help of one command
    Help {
        /// The command, by its name or its alias
        command: Option<String>,
    },
    /// Any other word is a command to run in the server, such as
    /// `select-pane -L` or `source-file`; a running server is required. An
    /// unknown word is not an error here: the server gets it as a command
    /// line and replies `unknown command`. Only a line that asks for help is
    /// answered here, without a server.
    #[command(external_subcommand)]
    Tmux(Vec<String>),
}

#[derive(Debug, Default, Args)]
struct NewSession {
    /// Name for the session.
    #[arg(short = 's')]
    name: Option<String>,
    /// Create the session without attaching to it.
    #[arg(short = 'd')]
    detached: bool,
    /// Use the session `-s` names if it exists, else create it. Without `-s`,
    /// the one you created or attached to last. With `-d`, an existing session
    /// is left as it is.
    #[arg(short = 'A')]
    reuse: bool,
    /// Print the session: to stdout with `-d`, else as a message on the client
    /// that attaches.
    #[arg(short = 'P')]
    print: bool,
    /// What `-P` prints, as a format (default `#{session_name}:`).
    #[arg(short = 'F', value_name = "FORMAT", requires = "print")]
    format: Option<String>,
    /// Command to run instead of the default shell.
    #[arg(last = true)]
    command: Vec<String>,
}

impl NewSession {
    /// The format `-P` prints with, or `None` without `-P`.
    fn print_format(&self) -> Option<String> {
        self.print.then(|| {
            self.format
                .clone()
                .unwrap_or_else(|| DEFAULT_PRINT_FORMAT.to_owned())
        })
    }

    /// The request for this session, from the working directory the client
    /// runs in, as `new -d` sends it: it does not attach. To attach, it goes
    /// in an [`AttachTarget::New`].
    fn into_request(self) -> flummux_protocol::NewSession {
        flummux_protocol::NewSession {
            print: self.print_format(),
            name: self.name,
            reuse: self.reuse,
            command: non_empty(self.command),
            cwd: std::env::current_dir().ok(),
            ..flummux_protocol::NewSession::new(DETACHED_SIZE)
        }
    }
}

fn main() -> ExitCode {
    let result = match Cli::try_parse() {
        Ok(cli) => run(cli),
        Err(misuse) if misuse.use_stderr() => misuse.exit(),
        Err(answer) => {
            command::write_output(&answer.render().to_string()).map(|()| ExitCode::SUCCESS)
        }
    };
    match result {
        Ok(code) => code,
        Err(err) => {
            // `writeln!`, not `eprintln!`: if stderr is gone there is nobody
            // left to tell.
            let _ = writeln!(io::stderr(), "flummux: {err:#}");
            ExitCode::FAILURE
        }
    }
}

/// Which server a session command talks to, and the config it may start it
/// with.
struct Setup {
    name: String,
    paths: SocketPaths,
    config: ConfigLoader,
}

impl Setup {
    fn new(socket_name: Option<String>, config: Option<&Path>) -> anyhow::Result<Setup> {
        let name = socket_name.unwrap_or_else(|| DEFAULT_SOCKET_NAME.to_owned());
        Ok(Setup {
            paths: from_env(&name)?,
            config: config::config_loader(config)?,
            name,
        })
    }
}

/// The socket of the server whose pane this process runs in, which `$FLUMMUX`
/// names, or `None` when there is none or `-L` names a server instead.
fn pane_server(socket_name: Option<&str>) -> anyhow::Result<Option<PathBuf>> {
    if socket_name.is_some() {
        return Ok(None);
    }
    let server_var = std::env::var_os(command::SERVER_VAR);
    let target = command::target(None, server_var.as_deref(), None)?;
    Ok(target.own_server.then_some(target.socket))
}

fn run(cli: Cli) -> anyhow::Result<ExitCode> {
    let command = cli
        .command
        .unwrap_or_else(|| Command::NewSession(NewSession::default()));
    let setup = || Setup::new(cli.socket_name.clone(), cli.config.as_deref());
    match command {
        Command::Help { command } => help::show(command.as_deref()),
        Command::Tmux(args) if flummux_server::asks_for_help(&args) => {
            help::show(args.first().map(String::as_str))
        }
        Command::Tmux(args) => command::run(cli.socket_name.as_deref(), args),
        #[cfg(feature = "mcp")]
        Command::Mcp => mcp::run(cli.socket_name.as_deref(), cli.config.as_deref()),
        #[cfg(not(feature = "mcp"))]
        Command::Mcp => bail!(NO_MCP),
        Command::Server => {
            let Setup { paths, config, .. } = setup()?;
            run_server(paths, config)
        }
        Command::AttachSession { target } => {
            refuse_unattachable()?;
            let action = Action::Attach(AttachTarget::Existing { target });
            run_client(&setup()?, action)
        }
        Command::NewSession(new) if new.detached => {
            match pane_server(cli.socket_name.as_deref())? {
                Some(socket) => create_on(&socket, new),
                None => run_client(&setup()?, Action::CreateDetached(new)),
            }
        }
        Command::NewSession(new) => {
            refuse_unattachable()?;
            let target = AttachTarget::New(new.into_request());
            run_client(&setup()?, Action::Attach(target))
        }
    }
}

/// Refuses to attach where that cannot work. The terminal comes first: as in
/// tmux, input that is not a terminal is reported as that even inside a pane,
/// where advice on nesting would not help.
fn refuse_unattachable() -> anyhow::Result<()> {
    flummux_client::require_terminal()?;
    refuse_nesting()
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

/// The server role: log to the file, panics included, detach from the starting
/// terminal, serve.
fn run_server(paths: SocketPaths, config: ConfigLoader) -> anyhow::Result<ExitCode> {
    ensure_private_dir(&paths.dir, rustix::process::getuid().as_raw())?;
    logging::init_server_logging(&paths.log, "info").context("cannot set up the log")?;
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
    let options = match ServeOptions::load(paths, config) {
        Ok(options) => options,
        Err(err) => {
            tracing::error!("{err}");
            return Err(err.into());
        }
    };
    let cwd = std::env::current_dir().unwrap_or_default();
    tracing::info!(pid = std::process::id(), cwd = %cwd.display(), "server starting");
    let outcome = serve_to_the_end(options).inspect_err(|err| tracing::error!("{err:#}"))?;
    // Another server already running is the expected result of a start-up
    // race between two clients, and while an old server shuts down, not a
    // failure: the client that started this one relies on success to try again.
    match outcome {
        ServeOutcome::Finished | ServeOutcome::AlreadyRunning => Ok(ExitCode::SUCCESS),
    }
}

/// Runs the server until it stops, on a runtime of its own.
fn serve_to_the_end(options: ServeOptions) -> anyhow::Result<ServeOutcome> {
    // A pane start or config read stuck on a hung mount must not hold up the
    // exit: `serve` has already waited, bounded, for every pane.
    Ok(run_then_abandon(Runtime::new()?, serve(options))?)
}

/// What a client run does once connected.
enum Action {
    Attach(AttachTarget),
    CreateDetached(NewSession),
}

/// The client role, in either form.
fn run_client(setup: &Setup, action: Action) -> anyhow::Result<ExitCode> {
    let Setup {
        name,
        paths,
        config,
    } = setup;
    // Best effort: a client that cannot log should still work. Anything it
    // logs goes to the file, as the terminal belongs to the screen.
    if ensure_private_dir(&paths.dir, rustix::process::getuid().as_raw()).is_ok() {
        let _ = logging::init_file_logging(&paths.log, "warn");
    }
    let runtime = Runtime::new()?;
    // The client's stdin is read on a blocking thread that only ends when a
    // key is pressed. Not waiting for it is what makes detaching immediate.
    run_then_abandon(runtime, async {
        let stream = greeting::connect_and_greet(&paths.socket, || {
            autostart::connect_or_start(paths, name, config)
        })
        .await?;
        match action {
            Action::Attach(target) => {
                let outcome = flummux_client::attach(stream, target).await?;
                Ok(exit_code(&outcome))
            }
            Action::CreateDetached(new) => {
                create_detached(stream, new).await?;
                Ok(ExitCode::SUCCESS)
            }
        }
    })
}

/// Runs `future` to completion, then shuts the runtime down without waiting
/// for its blocking pool.
///
/// Tasks are dropped, and work still on the pool is left to end with the
/// process. Callers use this once nothing on the pool has anywhere left to
/// report.
fn run_then_abandon<F: Future>(runtime: Runtime, future: F) -> F::Output {
    let output = runtime.block_on(future);
    runtime.shutdown_background();
    output
}

fn exit_code(outcome: &AttachOutcome) -> ExitCode {
    match outcome {
        AttachOutcome::SessionFailed { .. }
        | AttachOutcome::LostServer
        | AttachOutcome::Terminated
        | AttachOutcome::LostTty => ExitCode::FAILURE,
        AttachOutcome::Detached { .. }
        | AttachOutcome::SessionExited
        | AttachOutcome::ServerExiting => ExitCode::SUCCESS,
    }
}

/// Creates the session of `new -d` on the server at `socket`, which must
/// already be running.
fn create_on(socket: &Path, new: NewSession) -> anyhow::Result<ExitCode> {
    Runtime::new()?.block_on(async {
        let stream = greeting::connect_and_greet(socket, || command::connect(socket)).await?;
        create_detached(stream, new).await
    })?;
    Ok(ExitCode::SUCCESS)
}

/// Creates a session, or with `-A` finds one, without attaching, and waits
/// for the server's word that it exists. Writes the line of `-P`, if asked
/// for, to stdout.
async fn create_detached(
    mut stream: tokio::net::UnixStream,
    new: NewSession,
) -> anyhow::Result<()> {
    let request = ClientMessage::NewSession(new.into_request());
    write_message(&mut stream, &request).await?;
    match read_message::<_, ServerMessage>(&mut stream).await? {
        Some(ServerMessage::SessionCreated { output, .. }) => command::write_output(&output),
        Some(ServerMessage::Error { message }) => bail!(message),
        Some(other) => bail!("unexpected reply to the request: {other:?}"),
        None => bail!("the server closed the connection"),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use flummux_client::ClientError;
    use flummux_protocol::{CodecError, HandshakeError};

    use super::*;

    /// Only a guard against hangs.
    const GUARD: Duration = Duration::from_secs(10);

    #[test]
    fn work_stuck_on_the_blocking_pool_does_not_hold_up_the_exit() {
        let (release, stuck) = std::sync::mpsc::channel::<()>();
        let (started_tx, started) = std::sync::mpsc::channel();
        let (done_tx, done) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let runtime = Runtime::new().expect("a runtime");
            run_then_abandon(runtime, async move {
                drop(tokio::task::spawn_blocking(move || {
                    let _ = started_tx.send(());
                    let _ = stuck.recv();
                }));
                // Shutting down before the work starts could skip it.
                started.recv().expect("the blocking work starts");
            });
            let _ = done_tx.send(());
        });
        let finished = done.recv_timeout(GUARD);
        drop(release);
        assert!(finished.is_ok(), "the exit waited for stuck blocking work");
    }

    #[test]
    fn a_connection_error_names_its_cause_once() {
        let io = || io::Error::other("gone");
        let errors: [(anyhow::Error, &str); 4] = [
            (CodecError::from(io()).into(), "i/o error: gone"),
            (
                HandshakeError::from(CodecError::from(io())).into(),
                "i/o error: gone",
            ),
            (ClientError::from(io()).into(), "i/o error: gone"),
            (
                ClientError::from(CodecError::from(io())).into(),
                "protocol error: i/o error: gone",
            ),
        ];
        for (error, line) in errors {
            assert_eq!(format!("{error:#}"), line);
        }
    }

    fn parse_new(args: &[&str]) -> NewSession {
        match parse(args).command {
            Some(Command::NewSession(new)) => new,
            other => panic!("{args:?}: {other:?}"),
        }
    }

    #[test]
    fn new_takes_attach_or_create_and_print() {
        let new = parse_new(&["new", "-A", "-s", "work"]);
        assert!(new.reuse && !new.detached);
        assert_eq!(new.print_format(), None);
        let new = parse_new(&["new", "-AdP"]);
        assert!(new.reuse && new.detached);
        assert_eq!(new.print_format().as_deref(), Some("#{session_name}:"));
        let new = parse_new(&["new", "-dPF", "#{session_id}", "--", "cat", "-A"]);
        assert_eq!(new.print_format().as_deref(), Some("#{session_id}"));
        assert_eq!(new.command, ["cat", "-A"]);
        assert!(!new.reuse);
    }

    #[test]
    fn a_format_without_print_is_refused() {
        let refused = Cli::try_parse_from(["flummux", "new", "-d", "-F", "#S"]);
        assert_eq!(
            refused.expect_err("-F needs -P").kind(),
            clap::error::ErrorKind::MissingRequiredArgument
        );
    }

    #[test]
    fn a_session_that_failed_exits_non_zero() {
        let failed = AttachOutcome::SessionFailed {
            message: "%0 did not start".into(),
        };
        assert_eq!(
            format!("{:?}", exit_code(&failed)),
            format!("{:?}", ExitCode::FAILURE)
        );
    }

    fn parse(args: &[&str]) -> Cli {
        Cli::try_parse_from(std::iter::once("flummux").chain(args.iter().copied()))
            .expect("the command line parses")
    }

    /// Asserts that `args` parse to `select-pane -L` for `socket`.
    fn assert_select_pane(args: &[&str], socket: Option<&str>) {
        let cli = parse(args);
        assert_eq!(cli.socket_name.as_deref(), socket);
        assert!(matches!(
            cli.command,
            Some(Command::Tmux(args)) if args == ["select-pane", "-L"]
        ));
    }

    #[test]
    fn dash_l_after_command_belongs_to_the_command() {
        assert_select_pane(&["select-pane", "-L"], None);
    }

    #[test]
    fn dash_l_before_command_names_the_socket() {
        assert_select_pane(&["-L", "work", "select-pane", "-L"], Some("work"));
    }

    #[test]
    fn mcp_is_a_subcommand_that_takes_the_socket_name() {
        let cli = parse(&["mcp"]);
        assert_eq!(cli.socket_name, None);
        assert!(matches!(cli.command, Some(Command::Mcp)));
        let cli = parse(&["-L", "work", "mcp"]);
        assert_eq!(cli.socket_name.as_deref(), Some("work"));
        assert!(matches!(cli.command, Some(Command::Mcp)));
    }

    #[test]
    fn session_commands_still_take_the_global_options() {
        let cli = parse(&["new", "-d", "-L", "work"]);
        assert!(matches!(cli.command, Some(Command::NewSession(_))));
        let cli = parse(&["-L", "work", "-f", "x.toml", "attach"]);
        assert_eq!(cli.socket_name.as_deref(), Some("work"));
        assert_eq!(cli.config, Some(PathBuf::from("x.toml")));
    }
}
