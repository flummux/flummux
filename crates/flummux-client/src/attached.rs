//! The attached loop: raw input goes to the server, frames come back.

use crate::paint::Painter;
use crate::terminal::TerminalGuard;
use crossterm::terminal::size as terminal_size;
use flummux_protocol::{
    ClientMessage, CodecError, DetachReason, ServerMessage, Size, read_message, write_message,
};
use std::fmt;
use std::io::{self, Write};
use std::path::PathBuf;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};
use tokio::net::UnixStream;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// What to attach to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachTarget {
    /// Create a session and attach to it.
    New {
        /// Session name; the server picks one if absent.
        name: Option<String>,
        /// Command to run instead of the default shell.
        command: Option<Vec<String>>,
        /// Working directory for the command.
        cwd: Option<PathBuf>,
    },
    /// Attach to an existing session.
    Existing {
        /// Session name; the most recent session if absent.
        target: Option<String>,
    },
}

/// How an attachment ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachOutcome {
    /// The user detached.
    Detached {
        /// The session left behind.
        session: String,
    },
    /// The session's last pane exited.
    SessionExited {
        /// The session that ended.
        session: String,
    },
    /// The server is shutting down.
    ServerExiting,
    /// The connection to the server went away.
    LostServer,
}

impl fmt::Display for AttachOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AttachOutcome::Detached { session } => write!(f, "[detached (from session {session})]"),
            AttachOutcome::SessionExited { .. } => f.write_str("[exited]"),
            AttachOutcome::ServerExiting => f.write_str("[server exited]"),
            AttachOutcome::LostServer => f.write_str("[lost server]"),
        }
    }
}

/// Errors from attaching.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// Terminal or socket I/O failed.
    #[error("i/o error: {0}")]
    Io(#[from] io::Error),
    /// The server sent something undecodable.
    #[error("protocol error: {0}")]
    Codec(#[from] CodecError),
    /// The server refused the request.
    #[error("{0}")]
    Server(String),
}

/// Fallback when the host terminal cannot report its size.
const FALLBACK_SIZE: (u16, u16) = (80, 24);

/// Capacity of the queue between the socket reader task and the loop.
const SERVER_QUEUE: usize = 16;

/// The host terminal's size; a terminal that cannot be queried still gets a
/// usable attachment rather than a failure.
fn host_size() -> Size {
    let (cols, rows) = terminal_size().unwrap_or_else(|e| {
        tracing::warn!(error = %e, "cannot read the terminal size; assuming 80x24");
        FALLBACK_SIZE
    });
    Size::new(cols, rows)
}

/// Raw mode plus the painter's mode mirror, undone together.
///
/// Fields drop in declaration order after `drop` runs, so the modes are reset
/// first and raw mode is left last. Doing it in `Drop` covers early returns
/// and panics, not just the normal exit.
struct HostTerminal {
    painter: Painter,
    _guard: TerminalGuard,
}

impl Drop for HostTerminal {
    fn drop(&mut self) {
        if let Err(e) = self.painter.reset_modes(&mut io::stdout()) {
            tracing::warn!(error = %e, "failed to reset terminal modes");
        }
    }
}

fn request(target: AttachTarget, size: Size) -> ClientMessage {
    match target {
        AttachTarget::New { name, command, cwd } => ClientMessage::NewSession {
            name,
            command,
            cwd,
            size,
            attach: true,
        },
        AttachTarget::Existing { target } => ClientMessage::AttachSession { target, size },
    }
}

/// Attaches the host terminal to a session over `stream`, whose handshake
/// must already be done, and runs until the attachment ends.
///
/// The terminal is restored on every exit path, including panics. Nothing is
/// printed here; the caller reports the outcome once the terminal is back.
///
/// # Errors
///
/// Fails if the terminal cannot enter raw mode, the connection breaks while
/// the request is sent, the server refuses it, or sends an undecodable
/// message.
pub async fn attach(
    mut stream: UnixStream,
    target: AttachTarget,
) -> Result<AttachOutcome, ClientError> {
    // Registered before the first size read so a resize in between is not lost.
    let mut sigwinch = signal(SignalKind::window_change())?;
    let mut term = HostTerminal {
        painter: Painter::new(),
        _guard: TerminalGuard::enter()?,
    };
    write_message(&mut stream, &request(target, host_size())).await?;
    let (tx, resizes) = mpsc::channel(4);
    let watcher = tokio::spawn(async move {
        while sigwinch.recv().await.is_some() {
            if tx.send(host_size()).await.is_err() {
                break;
            }
        }
    });
    let result = run_attached(
        stream,
        tokio::io::stdin(),
        &mut io::stdout(),
        resizes,
        &mut term.painter,
    )
    .await;
    watcher.abort();
    result
}

/// Messages from the server, read on their own task.
///
/// `read_message` is not cancel-safe: dropping it inside `select!` after a
/// partial read would lose bytes and desynchronise the stream. A dedicated
/// task never has its read cancelled; the loop selects on the cancel-safe
/// channel instead.
struct ServerReader {
    messages: mpsc::Receiver<Result<ServerMessage, CodecError>>,
    task: JoinHandle<()>,
}

impl ServerReader {
    fn spawn<R: AsyncRead + Unpin + Send + 'static>(mut read: R) -> ServerReader {
        let (tx, messages) = mpsc::channel(SERVER_QUEUE);
        let task = tokio::spawn(async move {
            loop {
                match read_message(&mut read).await {
                    Ok(Some(msg)) => {
                        if tx.send(Ok(msg)).await.is_err() {
                            break;
                        }
                    }
                    // A clean end closes the channel, which the loop reads as
                    // a lost server.
                    Ok(None) => break,
                    Err(e) => {
                        // The loop may already be gone; nothing else to do.
                        let _ = tx.send(Err(e)).await;
                        break;
                    }
                }
            }
        });
        ServerReader { messages, task }
    }

    /// The next message; `None` when the server went away. A dropped or
    /// truncated connection counts as going away, only garbage is an error.
    async fn next(&mut self) -> Result<Option<ServerMessage>, ClientError> {
        match self.messages.recv().await {
            Some(Ok(msg)) => Ok(Some(msg)),
            None | Some(Err(CodecError::Io(_) | CodecError::Truncated)) => Ok(None),
            Some(Err(e)) => Err(e.into()),
        }
    }
}

impl Drop for ServerReader {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Sends one message; `false` means the server is gone.
async fn send<W: AsyncWrite + Unpin>(
    write: &mut W,
    msg: &ClientMessage,
) -> Result<bool, ClientError> {
    match write_message(write, msg).await {
        Ok(()) => Ok(true),
        Err(CodecError::Io(e)) => {
            tracing::debug!(error = %e, "server connection closed while sending");
            Ok(false)
        }
        Err(e) => Err(e.into()),
    }
}

/// Handles one server message; `Some` ends the attachment.
fn handle_server<O: Write>(
    msg: ServerMessage,
    session: &str,
    out: &mut O,
    painter: &mut Painter,
) -> Result<Option<AttachOutcome>, ClientError> {
    match msg {
        ServerMessage::Frame(frame) => painter.paint(out, &frame)?,
        ServerMessage::Detached { reason } => {
            let session = session.to_owned();
            return Ok(Some(match reason {
                DetachReason::Requested => AttachOutcome::Detached { session },
                DetachReason::SessionExited => AttachOutcome::SessionExited { session },
                DetachReason::ServerExiting => AttachOutcome::ServerExiting,
            }));
        }
        ServerMessage::HostModes {
            mouse,
            focus_events,
        } => painter.set_host_modes(out, mouse, focus_events)?,
        // After attaching, the server reports refused input or resizes with
        // Error and carries on; ending the session over one would be wrong.
        ServerMessage::Error { message } => {
            tracing::warn!(%message, "server reported a non-fatal error");
        }
        other => tracing::warn!(?other, "ignoring unexpected server message"),
    }
    Ok(None)
}

/// Waits for the server to confirm the attachment and returns the session name.
async fn await_attached(reader: &mut ServerReader) -> Result<Option<String>, ClientError> {
    match reader.next().await? {
        None => Ok(None),
        Some(ServerMessage::Attached { name }) => Ok(Some(name)),
        Some(ServerMessage::Error { message }) => Err(ClientError::Server(message)),
        Some(other) => Err(ClientError::Server(format!(
            "unexpected reply to the attach request: {other:?}"
        ))),
    }
}

/// The testable core: the request is already sent on `conn`. Runs until the
/// attachment ends, then resets the terminal modes the frames turned on.
pub(crate) async fn run_attached<S, I, O>(
    conn: S,
    input: I,
    out: &mut O,
    resizes: mpsc::Receiver<Size>,
    painter: &mut Painter,
) -> Result<AttachOutcome, ClientError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    I: AsyncRead + Unpin,
    O: Write,
{
    let result = event_loop(conn, input, out, resizes, painter).await;
    if let Err(e) = painter.reset_modes(out) {
        tracing::warn!(error = %e, "failed to reset terminal modes");
    }
    result
}

async fn event_loop<S, I, O>(
    conn: S,
    mut input: I,
    out: &mut O,
    mut resizes: mpsc::Receiver<Size>,
    painter: &mut Painter,
) -> Result<AttachOutcome, ClientError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    I: AsyncRead + Unpin,
    O: Write,
{
    let (read, mut write) = tokio::io::split(conn);
    let mut reader = ServerReader::spawn(read);
    let Some(session) = await_attached(&mut reader).await? else {
        return Ok(AttachOutcome::LostServer);
    };
    let mut buf = [0u8; 4096];
    let mut input_open = true;
    let mut resizes_open = true;
    loop {
        let outgoing = tokio::select! {
            msg = reader.next() => match msg? {
                None => return Ok(AttachOutcome::LostServer),
                Some(msg) => {
                    if let Some(outcome) = handle_server(msg, &session, out, painter)? {
                        return Ok(outcome);
                    }
                    continue;
                }
            },
            n = input.read(&mut buf), if input_open => match n? {
                // End of input stops forwarding, not the session view.
                0 => {
                    input_open = false;
                    continue;
                }
                n => ClientMessage::Input(buf[..n].to_vec()),
            },
            size = resizes.recv(), if resizes_open => if let Some(size) = size {
                ClientMessage::Resize(Size::new(size.cols, size.rows))
            } else {
                resizes_open = false;
                continue;
            },
        };
        if !send(&mut write, &outgoing).await? {
            return Ok(AttachOutcome::LostServer);
        }
    }
}

#[cfg(test)]
mod tests;
