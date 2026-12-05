//! The attached loop: raw input goes to the server, frames come back.

use crate::paint::Painter;
use crate::signals::{HostEvents, HostSignals, host_size, stopped};
use crate::terminal::TerminalGuard;
use flummux_protocol::{
    ClientMessage, CodecError, DetachReason, ServerMessage, Size, read_message, write_message,
};
use std::fmt;
use std::io::{self, Write};
use std::path::PathBuf;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};
use tokio::net::UnixStream;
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
    /// The client was told to terminate (SIGTERM).
    Terminated,
    /// The client's terminal hung up (SIGHUP).
    LostTty,
}

impl fmt::Display for AttachOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AttachOutcome::Detached { session } => write!(f, "[detached (from session {session})]"),
            AttachOutcome::SessionExited { .. } => f.write_str("[exited]"),
            AttachOutcome::ServerExiting => f.write_str("[server exited]"),
            AttachOutcome::LostServer => f.write_str("[lost server]"),
            AttachOutcome::Terminated => f.write_str("[terminated]"),
            AttachOutcome::LostTty => f.write_str("[lost tty]"),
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

/// Capacity of the queue between the socket reader task and the loop.
const SERVER_QUEUE: usize = 16;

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
/// SIGTERM and SIGHUP end the attachment as [`AttachOutcome::Terminated`]
/// and [`AttachOutcome::LostTty`] rather than killing the process. The
/// terminal is restored on every exit path, including those signals and
/// panics. Nothing is printed here; the caller reports the outcome once the
/// terminal is back.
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
    // Registered before the first size read so a resize in between is not
    // lost, and before raw mode so SIGTERM and SIGHUP end the loop instead of
    // the process.
    let signals = HostSignals::register()?;
    let mut term = HostTerminal {
        painter: Painter::new(),
        _guard: TerminalGuard::enter()?,
    };
    let size = host_size();
    write_message(&mut stream, &request(target, size)).await?;
    let (events, watcher) = signals.spawn(size);
    let result = run_attached(
        stream,
        tokio::io::stdin(),
        &mut io::stdout(),
        events,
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
/// attachment ends, by the server or by a stop in `events`, then resets the
/// terminal modes the frames turned on. `events` also carries host resizes.
pub(crate) async fn run_attached<S, I, O>(
    conn: S,
    input: I,
    out: &mut O,
    events: HostEvents,
    painter: &mut Painter,
) -> Result<AttachOutcome, ClientError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    I: AsyncRead + Unpin,
    O: Write,
{
    let (read, write) = tokio::io::split(conn);
    let reader = ServerReader::spawn(read);
    let result = event_loop(reader, write, input, out, events, painter).await;
    if let Err(e) = painter.reset_modes(out) {
        tracing::warn!(error = %e, "failed to reset terminal modes");
    }
    result
}

/// Runs the attachment over the connection's two directions until it ends.
async fn event_loop<W, I, O>(
    mut reader: ServerReader,
    mut write: W,
    mut input: I,
    out: &mut O,
    events: HostEvents,
    painter: &mut Painter,
) -> Result<AttachOutcome, ClientError>
where
    W: AsyncWrite + Unpin,
    I: AsyncRead + Unpin,
    O: Write,
{
    let HostEvents { mut size, stop } = events;
    let mut stop = std::pin::pin!(stopped(stop));
    let session = tokio::select! {
        reply = await_attached(&mut reader) => match reply? {
            Some(session) => session,
            None => return Ok(AttachOutcome::LostServer),
        },
        outcome = &mut stop => return Ok(outcome),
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
            changed = size.changed(), if resizes_open => if changed.is_ok() {
                ClientMessage::Resize(*size.borrow_and_update())
            } else {
                resizes_open = false;
                continue;
            },
            outcome = &mut stop => return Ok(outcome),
        };
        let sent = tokio::select! {
            sent = send(&mut write, &outgoing) => sent?,
            outcome = &mut stop => return Ok(outcome),
        };
        if !sent {
            return Ok(AttachOutcome::LostServer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flummux_protocol::{
        Cell, CellRun, Cursor, DetachReason, FrameUpdate, TermModes, read_message, write_message,
    };
    use std::future::Future;
    use std::pin::Pin;
    use std::task::{Context, Poll};
    use std::time::Duration;
    use tokio::io::{DuplexStream, ReadBuf};
    use tokio::sync::{oneshot, watch};

    struct Run {
        result: Result<AttachOutcome, ClientError>,
        out: String,
        seen: Vec<ClientMessage>,
    }

    fn hi_frame() -> ServerMessage {
        let cell = |ch| Cell {
            ch,
            ..Cell::blank()
        };
        ServerMessage::Frame(FrameUpdate {
            size: Size::new(80, 24),
            full: true,
            runs: vec![CellRun {
                row: 0,
                col: 0,
                cells: vec![cell('h'), cell('i')],
            }],
            cursor: Cursor {
                row: 0,
                col: 2,
                visible: true,
            },
            modes: TermModes::default(),
        })
    }

    async fn send(s: &mut DuplexStream, msgs: &[ServerMessage]) {
        for m in msgs {
            write_message(s, m).await.unwrap();
        }
    }

    /// Reads client messages until `done` accepts the accumulated list.
    async fn read_until(
        s: &mut DuplexStream,
        done: impl Fn(&[ClientMessage]) -> bool,
    ) -> Vec<ClientMessage> {
        let mut seen = Vec::new();
        while !done(&seen) {
            seen.push(read_message(s).await.unwrap().expect("client closed early"));
        }
        seen
    }

    /// Attaches, collects client messages until `done`, then detaches.
    async fn serve_until(
        s: &mut DuplexStream,
        done: impl Fn(&[ClientMessage]) -> bool,
    ) -> Vec<ClientMessage> {
        send(s, &[attached()]).await;
        let seen = read_until(s, done).await;
        send(s, &[detach()]).await;
        seen
    }

    /// Runs the client against a scripted server. The script returns what it
    /// saw from the client; dropping the stream afterwards is the EOF case.
    ///
    /// The script also gets the stop sender, so it can end the attachment the
    /// way a host signal does; dropping it unsent means no signal arrives.
    async fn drive<F, Fut>(input: &'static [u8], resizes: &[Size], script: F) -> Run
    where
        F: FnOnce(DuplexStream, oneshot::Sender<AttachOutcome>) -> Fut,
        Fut: Future<Output = Vec<ClientMessage>>,
    {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let (tx, size) = watch::channel(Size::new(80, 24));
        for resize in resizes {
            tx.send(*resize).unwrap();
        }
        drop(tx);
        let (stop_tx, stop_rx) = oneshot::channel();
        let events = HostEvents {
            size,
            stop: stop_rx,
        };
        let mut out = Vec::new();
        let mut painter = Painter::new();
        let both = async {
            tokio::join!(
                run_attached(client, input, &mut out, events, &mut painter),
                script(server, stop_tx)
            )
        };
        let (result, seen) = tokio::time::timeout(Duration::from_secs(10), both)
            .await
            .expect("attach loop hung");
        Run {
            result,
            out: String::from_utf8_lossy(&out).into_owned(),
            seen,
        }
    }

    /// Runs the client against a server that sends `msgs` and then hangs up.
    async fn drive_script(msgs: Vec<ServerMessage>) -> Run {
        drive(b"", &[], |mut s, _stop| async move {
            send(&mut s, &msgs).await;
            Vec::new()
        })
        .await
    }

    /// Reads client messages until the client closes the connection, so the
    /// server never ends the attachment itself.
    async fn until_closed(s: &mut DuplexStream) -> Vec<ClientMessage> {
        let mut seen = Vec::new();
        while let Ok(Some(m)) = read_message(s).await {
            seen.push(m);
        }
        seen
    }

    /// The forwarded input proves the client is past the reply wait. The
    /// frame is queued with the reply, so it is painted before the client
    /// waits again and the script can send the stop.
    #[tokio::test]
    async fn a_stop_signal_ends_a_live_attachment_and_resets_modes() {
        for outcome in [AttachOutcome::Terminated, AttachOutcome::LostTty] {
            let signal = outcome.clone();
            let run = drive(b"x", &[], |mut s, stop| async move {
                send(&mut s, &[attached(), hi_frame()]).await;
                let mut seen = read_until(&mut s, |m| !m.is_empty()).await;
                stop.send(signal).unwrap();
                seen.extend(until_closed(&mut s).await);
                seen
            })
            .await;
            assert_eq!(run.result.unwrap(), outcome);
            assert_eq!(run.seen, [ClientMessage::Input(b"x".to_vec())]);
            let (painted, reset) = (run.out.find("hi"), run.out.find("\x1b[?2004l"));
            assert!(painted.is_some() && painted < reset, "{:?}", run.out);
        }
    }

    /// A connection that reports through `pending` the first time a write
    /// returns `Pending`.
    struct SignalsPendingWrite {
        inner: DuplexStream,
        pending: Option<oneshot::Sender<()>>,
    }

    impl AsyncRead for SignalsPendingWrite {
        fn poll_read(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            Pin::new(&mut self.inner).poll_read(cx, buf)
        }
    }

    impl AsyncWrite for SignalsPendingWrite {
        fn poll_write(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<io::Result<usize>> {
            let polled = Pin::new(&mut self.inner).poll_write(cx, buf);
            if polled.is_pending()
                && let Some(pending) = self.pending.take()
            {
                let _ = pending.send(());
            }
            polled
        }

        fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Pin::new(&mut self.inner).poll_flush(cx)
        }

        fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Pin::new(&mut self.inner).poll_shutdown(cx)
        }
    }

    /// The connection buffer is smaller than one input frame and nothing
    /// reads it, so the client's write stays pending until the stop. The stop
    /// is sent only once a write has returned `Pending`, which proves the
    /// client is in the send.
    #[tokio::test]
    async fn a_stop_signal_ends_the_attachment_while_an_input_write_is_pending() {
        let (client, mut server) = tokio::io::duplex(4);
        let (pending_tx, pending_rx) = oneshot::channel();
        let client = SignalsPendingWrite {
            inner: client,
            pending: Some(pending_tx),
        };
        let (stop_tx, stop_rx) = oneshot::channel();
        let (_size_tx, size) = watch::channel(Size::new(80, 24));
        let events = HostEvents {
            size,
            stop: stop_rx,
        };
        let mut out = Vec::new();
        let mut painter = Painter::new();
        let script = async {
            send(&mut server, &[attached()]).await;
            pending_rx
                .await
                .expect("the client never blocked on a write");
            stop_tx.send(AttachOutcome::Terminated).unwrap();
        };
        let both = async {
            tokio::join!(
                run_attached(client, &b"xxxxxxxx"[..], &mut out, events, &mut painter),
                script
            )
            .0
        };
        let result = tokio::time::timeout(Duration::from_secs(10), both)
            .await
            .expect("a pending write blocked the stop");
        assert_eq!(result.unwrap(), AttachOutcome::Terminated);
    }

    #[tokio::test]
    async fn termination_before_the_server_replies_ends_the_attachment() {
        let run = drive(b"", &[], |mut s, stop| async move {
            stop.send(AttachOutcome::Terminated).unwrap();
            until_closed(&mut s).await
        })
        .await;
        assert_eq!(run.result.unwrap(), AttachOutcome::Terminated);
        assert_eq!(run.seen, []);
    }

    #[tokio::test]
    async fn a_resize_burst_sends_only_the_latest_size() {
        let burst = [Size::new(100, 40), Size::new(110, 45), Size::new(120, 50)];
        let run = drive(b"", &burst, |mut s, _stop| async move {
            serve_until(&mut s, |m| !m.is_empty()).await
        })
        .await;
        assert_eq!(run.seen, [ClientMessage::Resize(Size::new(120, 50))]);
    }

    fn detach() -> ServerMessage {
        ServerMessage::Detached {
            reason: DetachReason::Requested,
        }
    }

    fn attached() -> ServerMessage {
        ServerMessage::Attached { name: "0".into() }
    }

    #[tokio::test]
    async fn frames_are_painted() {
        let run = drive_script(vec![attached(), hi_frame(), detach()]).await;
        assert!(run.out.contains("hi"), "{:?}", run.out);
    }

    #[tokio::test]
    async fn input_bytes_are_forwarded_verbatim() {
        let run = drive(b"\x02d\x1b[A", &[], |mut s, _stop| async move {
            serve_until(&mut s, |m| input_len(m) >= 5).await
        })
        .await;
        let bytes: Vec<u8> = run
            .seen
            .iter()
            .filter_map(|m| match m {
                ClientMessage::Input(b) => Some(b.clone()),
                _ => None,
            })
            .flatten()
            .collect();
        assert_eq!(bytes, b"\x02d\x1b[A");
    }

    fn input_len(msgs: &[ClientMessage]) -> usize {
        msgs.iter()
            .map(|m| match m {
                ClientMessage::Input(b) => b.len(),
                _ => 0,
            })
            .sum()
    }

    #[tokio::test]
    async fn resize_is_sent() {
        let run = drive(b"", &[Size::new(100, 40)], |mut s, _stop| async move {
            serve_until(&mut s, |m| !m.is_empty()).await
        })
        .await;
        assert_eq!(run.seen, [ClientMessage::Resize(Size::new(100, 40))]);
    }

    #[tokio::test]
    async fn detached_returns_outcome() {
        let run = drive_script(vec![attached(), detach()]).await;
        assert!(matches!(
            run.result,
            Ok(AttachOutcome::Detached { ref session }) if session == "0"
        ));
    }

    #[tokio::test]
    async fn session_exit_and_server_exit_are_distinguished() {
        for (reason, expected) in [
            (
                DetachReason::SessionExited,
                AttachOutcome::SessionExited {
                    session: "0".into(),
                },
            ),
            (DetachReason::ServerExiting, AttachOutcome::ServerExiting),
        ] {
            let run = drive_script(vec![attached(), ServerMessage::Detached { reason }]).await;
            assert_eq!(run.result.unwrap(), expected);
        }
    }

    #[tokio::test]
    async fn server_eof_restores_and_reports_lost_server() {
        let run = drive_script(vec![attached(), hi_frame()]).await;
        assert_eq!(run.result.unwrap(), AttachOutcome::LostServer);
        assert!(run.out.contains("\x1b[?2004l"), "{:?}", run.out);
    }

    #[tokio::test]
    async fn error_after_attach_is_not_fatal() {
        let error = ServerMessage::Error {
            message: "pane busy".into(),
        };
        let run = drive_script(vec![attached(), error, hi_frame(), detach()]).await;
        assert!(run.out.contains("hi"), "{:?}", run.out);
        assert!(matches!(run.result, Ok(AttachOutcome::Detached { .. })));
    }

    #[tokio::test]
    async fn server_error_is_returned() {
        let error = ServerMessage::Error {
            message: "no sessions".into(),
        };
        let run = drive_script(vec![error]).await;
        assert!(matches!(
            run.result,
            Err(ClientError::Server(ref m)) if m == "no sessions"
        ));
    }

    #[tokio::test]
    async fn mouse_on_writes_enable_and_teardown_disables() {
        let host = |mouse| ServerMessage::HostModes {
            mouse,
            focus_events: false,
        };
        let run = drive_script(vec![attached(), host(true), hi_frame()]).await;
        let enable = run.out.find("\x1b[?1000h\x1b[?1002h\x1b[?1006h");
        let teardown = run.out.rfind("\x1b[?1006l\x1b[?1002l\x1b[?1000l");
        assert!(enable.is_some(), "{:?}", run.out);
        assert!(teardown > enable, "{:?}", run.out);
        let off = drive_script(vec![attached(), host(true), host(false), detach()]).await;
        assert_eq!(off.out.matches("\x1b[?1000l").count(), 2, "{:?}", off.out);
        let never = drive_script(vec![attached(), host(false), detach()]).await;
        assert!(!never.out.contains("\x1b[?1000h"), "{:?}", never.out);
    }

    #[tokio::test]
    async fn focus_events_on_writes_enable_and_teardown_disables() {
        let host = |focus_events| ServerMessage::HostModes {
            mouse: false,
            focus_events,
        };
        let run = drive_script(vec![attached(), host(true), hi_frame()]).await;
        let enable = run.out.find("\x1b[?1004h");
        let teardown = run.out.rfind("\x1b[?1004l");
        assert!(enable.is_some(), "{:?}", run.out);
        assert!(teardown > enable, "{:?}", run.out);
        let off = drive_script(vec![attached(), host(true), host(false), detach()]).await;
        assert_eq!(off.out.matches("\x1b[?1004l").count(), 2, "{:?}", off.out);
        let never = drive_script(vec![attached(), host(false), detach()]).await;
        assert!(!never.out.contains("\x1b[?1004h"), "{:?}", never.out);
    }

    #[test]
    fn outcomes_display_as_exit_lines() {
        let shown = |o: AttachOutcome| o.to_string();
        assert_eq!(
            shown(AttachOutcome::Detached {
                session: "work".into()
            }),
            "[detached (from session work)]"
        );
        assert_eq!(
            shown(AttachOutcome::SessionExited {
                session: "x".into()
            }),
            "[exited]"
        );
        assert_eq!(shown(AttachOutcome::ServerExiting), "[server exited]");
        assert_eq!(shown(AttachOutcome::LostServer), "[lost server]");
        assert_eq!(shown(AttachOutcome::Terminated), "[terminated]");
        assert_eq!(shown(AttachOutcome::LostTty), "[lost tty]");
    }
}
