//! `flummux <command>`: runs one command line in the server, prints the
//! command's output and reports how it went.

use std::ffi::OsStr;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, bail};
use flummux_protocol::{
    ClientMessage, DEFAULT_SOCKET_NAME, ServerMessage, from_env, read_message, write_message,
};
use tokio::net::UnixStream;
use tokio::runtime::Runtime;

/// Set inside every pane: `<socket>,<server pid>`.
pub(crate) const SERVER_VAR: &str = "FLUMMUX";
/// Set inside every pane: the pane's id, such as `%3`.
pub(crate) const PANE_VAR: &str = "FLUMMUX_PANE";

/// The socket a pane's `$FLUMMUX` names, if `var` is a well-formed value
/// (`<socket>,<pid>`).
pub(crate) fn socket_from_env(var: Option<&OsStr>) -> Option<PathBuf> {
    let text = var?.to_str()?;
    let (socket, pid) = text.rsplit_once(',')?;
    pid.parse::<u32>().ok()?;
    (!socket.is_empty()).then(|| PathBuf::from(socket))
}

/// The number in a pane id such as `%3`.
fn pane_from_env(var: Option<&OsStr>) -> anyhow::Result<Option<u32>> {
    let Some(text) = var else {
        return Ok(None);
    };
    let id = text
        .to_str()
        .and_then(|text| text.strip_prefix('%'))
        .and_then(|digits| digits.parse().ok());
    match id {
        Some(id) => Ok(Some(id)),
        None => bail!(
            "${PANE_VAR} is {}, not a pane id like %3",
            text.to_string_lossy()
        ),
    }
}

/// Where a command goes.
pub(crate) struct Target {
    /// The server's socket.
    pub(crate) socket: PathBuf,
    /// The pane `$FLUMMUX_PANE` names, when that pane belongs to the server.
    pub(crate) pane: Option<u32>,
    /// Whether the socket is the one the pane's own `$FLUMMUX` names. That
    /// server ran when the pane started and may be gone since.
    pub(crate) own_server: bool,
}

/// Where a command goes: the server named by `-L` if given, else the one the
/// pane's `$FLUMMUX` names, else the default one; and the pane `$FLUMMUX_PANE`
/// names, when that pane belongs to the chosen server.
pub(crate) fn target(
    socket_name: Option<&str>,
    server_var: Option<&OsStr>,
    pane_var: Option<&OsStr>,
) -> anyhow::Result<Target> {
    let from_pane = socket_from_env(server_var);
    let socket = match (socket_name, &from_pane) {
        (Some(name), _) => from_env(name)?.socket,
        (None, Some(socket)) => socket.clone(),
        (None, None) => from_env(DEFAULT_SOCKET_NAME)?.socket,
    };
    let own_server = from_pane.as_ref() == Some(&socket);
    let pane = if own_server {
        pane_from_env(pane_var)?
    } else {
        None
    };
    Ok(Target {
        socket,
        pane,
        own_server,
    })
}

/// Runs `args` (a command word and its arguments) in the running server and
/// waits for its answer. Writes the command's output, if any, to stdout as it
/// is, the command's warnings to stderr, and returns an error carrying the
/// command's error.
pub(crate) fn run(socket_name: Option<&str>, args: Vec<String>) -> anyhow::Result<ExitCode> {
    let server_var = std::env::var_os(SERVER_VAR);
    let pane_var = std::env::var_os(PANE_VAR);
    let Target { socket, pane, .. } =
        target(socket_name, server_var.as_deref(), pane_var.as_deref())?;
    let runtime = Runtime::new()?;
    let (output, error) = runtime.block_on(send(&socket, args, pane))?;
    write_output(&output)?;
    match error {
        Some(message) => bail!(message),
        None => Ok(ExitCode::SUCCESS),
    }
}

/// Writes `output` to stdout as it is: what a command prints, the line of
/// `new -d -P`, help and the version.
pub(crate) fn write_output(output: &str) -> anyhow::Result<()> {
    print_output(&mut io::stdout().lock(), output).context("cannot write the output")
}

/// Writes `output` to `out` as it is and flushes. Empty output touches
/// nothing, and a reader that has gone (a broken pipe, as with `| head`) is
/// not an error.
fn print_output(out: &mut impl Write, output: &str) -> io::Result<()> {
    if output.is_empty() {
        return Ok(());
    }
    match out.write_all(output.as_bytes()).and_then(|()| out.flush()) {
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        result => result,
    }
}

/// Connects to the server at `socket`, which must already be running.
pub(crate) async fn connect(socket: &Path) -> anyhow::Result<UnixStream> {
    try_connect(socket)
        .await?
        .with_context(|| format!("no server running on {}", socket.display()))
}

/// Connects to the server at `socket`; `None` when there is no socket, or
/// one nobody is listening on any more.
pub(crate) async fn try_connect(socket: &Path) -> anyhow::Result<Option<UnixStream>> {
    match UnixStream::connect(socket).await {
        Ok(stream) => Ok(Some(stream)),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            Ok(None)
        }
        Err(e) => Err(e).context("cannot connect to the server"),
    }
}

/// Sends the command and returns what it output and the error it ended with.
async fn send(
    socket: &Path,
    args: Vec<String>,
    pane: Option<u32>,
) -> anyhow::Result<(String, Option<String>)> {
    let mut stream = crate::greeting::connect_and_greet(socket, || connect(socket)).await?;
    write_message(&mut stream, &ClientMessage::Command { args, pane }).await?;
    loop {
        match read_message::<_, ServerMessage>(&mut stream).await? {
            Some(ServerMessage::Warning { message }) => print_warning(&message),
            Some(ServerMessage::CommandResult { error, output }) => return Ok((output, error)),
            Some(ServerMessage::Error { message }) => bail!(message),
            Some(other) => bail!("unexpected reply to the command: {other:?}"),
            None => bail!("the server closed the connection"),
        }
    }
}

/// Writes `warning` to stderr as `flummux: warning: WARNING`. A stderr that
/// cannot be written to loses the warning and nothing else.
pub(crate) fn print_warning(warning: &str) {
    let _ = writeln!(io::stderr(), "flummux: warning: {warning}");
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::time::Duration;

    use super::*;

    fn var(text: &str) -> OsString {
        text.into()
    }

    #[test]
    fn socket_from_env_parses_path_and_pid() {
        let parse = |text: &str| socket_from_env(Some(&var(text)));
        assert_eq!(
            parse("/run/flummux/default,4242"),
            Some("/run/flummux/default".into())
        );
        assert_eq!(
            parse("/odd,name/default,7"),
            Some("/odd,name/default".into())
        );
        assert_eq!(parse("/run/flummux/default"), None);
        assert_eq!(parse("/run/flummux/default,pid"), None);
        assert_eq!(parse(",4242"), None);
        assert_eq!(socket_from_env(None), None);
    }

    #[test]
    fn pane_comes_from_the_environment_of_the_servers_own_panes() {
        let server = var("/run/f/work,9");
        let pane = var("%3");
        let own = target(None, Some(&server), Some(&pane)).unwrap();
        assert_eq!((own.socket, own.pane), ("/run/f/work".into(), Some(3)));
        let none = target(None, None, Some(&pane)).unwrap();
        assert_eq!(none.pane, None, "without $FLUMMUX the pane has no server");
        let other = target(Some("other"), Some(&server), Some(&pane)).unwrap();
        assert_eq!(other.pane, None, "another server's pane ids mean nothing");
        assert!(target(None, Some(&server), Some(&var("three"))).is_err());
    }

    #[test]
    fn own_server_is_the_server_the_panes_variable_names() {
        let server = var("/run/f/work,9");
        let pane = var("%3");
        assert!(target(None, Some(&server), Some(&pane)).unwrap().own_server);
        assert!(!target(None, None, Some(&pane)).unwrap().own_server);
        let other = target(Some("other"), Some(&server), Some(&pane)).unwrap();
        assert!(!other.own_server);
        for malformed in ["", "/run/f/work", "/run/f/work,pid"] {
            let fallback = target(None, Some(&var(malformed)), None).unwrap();
            assert!(!fallback.own_server, "{malformed:?}");
        }
    }

    /// A writer whose every call fails with one kind of error.
    struct Failing(io::ErrorKind);

    impl Write for Failing {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(self.0.into())
        }

        fn flush(&mut self) -> io::Result<()> {
            Err(self.0.into())
        }
    }

    #[test]
    fn output_is_written_as_it_is() {
        let mut buf = Vec::new();
        print_output(&mut buf, "a\nb").unwrap();
        assert_eq!(buf, b"a\nb");
    }

    #[test]
    fn empty_output_writes_nothing() {
        print_output(&mut Failing(io::ErrorKind::Other), "").unwrap();
    }

    #[test]
    fn a_reader_that_has_gone_is_not_an_error() {
        print_output(&mut Failing(io::ErrorKind::BrokenPipe), "x").unwrap();
    }

    #[test]
    fn other_write_errors_are_reported() {
        let err = print_output(&mut Failing(io::ErrorKind::PermissionDenied), "x").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    }

    #[tokio::test(start_paused = true)]
    async fn a_server_that_never_answers_a_command_is_named() {
        let dir = tempfile::Builder::new()
            .prefix("fxc")
            .tempdir_in("/tmp")
            .unwrap();
        let socket = dir.path().join("s");
        let _silent = tokio::net::UnixListener::bind(&socket).unwrap();
        let command = send(&socket, vec!["list-sessions".to_owned()], None);
        let result = tokio::time::timeout(Duration::from_secs(60), command).await;
        let err = result.expect("the command gives up by itself").unwrap_err();
        assert_eq!(
            format!("{err:#}"),
            format!(
                "the server on {} did not answer within 5 seconds",
                socket.display()
            )
        );
    }
}
