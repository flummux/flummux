//! `flummux <command>`: runs one command line in the server, prints the
//! command's output and reports how it went.

use std::io::{self, Write};
use std::process::ExitCode;

use anyhow::{Context, bail};
use flummux_protocol::{ClientMessage, ServerMessage, read_message, write_message};
use tokio::runtime::Runtime;

use crate::server::{PANE_VAR, Server};

/// Runs `args` (a command word and its arguments) in `server`, which must
/// already be running, and waits for its answer. Writes the command's output,
/// if any, to stdout as it is, the command's warnings to stderr, and returns
/// an error carrying the command's error.
pub(crate) fn run(server: &Server, args: Vec<String>) -> anyhow::Result<ExitCode> {
    let pane = server.pane(std::env::var_os(PANE_VAR).as_deref())?;
    let runtime = Runtime::new()?;
    let (output, error) = runtime.block_on(send(server, args, pane))?;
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

/// Sends the command and returns what it output and the error it ended with.
async fn send(
    server: &Server,
    args: Vec<String>,
    pane: Option<u32>,
) -> anyhow::Result<(String, Option<String>)> {
    let mut stream = server.connect(None).await?;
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
    use std::ffi::OsStr;
    use std::time::Duration;

    use flummux_protocol::server_var;

    use super::*;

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
        let server = Server::choose(None, Some(OsStr::new(&server_var(&socket, 1)))).unwrap();
        let command = send(&server, vec!["list-sessions".to_owned()], None);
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
