//! The attached loop: raw input goes to the server, without the terminal's own
//! answers to what the client asked it; frames come back.

use crate::host_colors::{ColorAnswers, Taken};
use crate::renderer::{CloseWait, Renderer};
use crate::signals::{HostEvents, HostSignals, host_size, stopped};
use crate::terminal::TerminalGuard;
use flummux_protocol::{
    ClientEnvironment, ClientMessage, CodecError, DetachReason, HostTerminal, NewSession,
    ServerMessage, Size, read_message, write_message,
};
use std::fmt;
use std::io::{self, Write};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};
use tokio::net::UnixStream;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;

/// What to attach to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachTarget {
    /// Attach to the session this request creates, or with its `reuse`, to
    /// the one that is already there. [`attach`] sets the request's
    /// `attach`, whatever it is here.
    New(NewSession),
    /// Attach to an existing session.
    Existing {
        /// Session name; the session a person created or attached to last if
        /// absent.
        target: Option<String>,
        /// The variables that the session takes from this client.
        environment: ClientEnvironment,
    },
}

/// How an attachment ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachOutcome {
    /// The user detached.
    Detached {
        /// The session the client was in when it detached, by its name then.
        session: String,
    },
    /// The session's last pane exited.
    SessionExited,
    /// The session ended, and the server's last word before ending it was
    /// the error `message` (a pane that could not start).
    SessionFailed {
        /// The error the server reported just before the session ended.
        message: String,
    },
    /// The server is shutting down.
    ServerExiting,
    /// The connection to the server went away without the server saying why.
    LostServer,
    /// The client was told to terminate (SIGTERM).
    Terminated,
    /// The client's terminal hung up: it sent SIGHUP or its input ended.
    LostTty,
}

impl fmt::Display for AttachOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AttachOutcome::Detached { session } => write!(f, "[detached (from session {session})]"),
            AttachOutcome::SessionExited => f.write_str("[exited]"),
            AttachOutcome::SessionFailed { message } => write!(f, "[exited: {message}]"),
            AttachOutcome::ServerExiting => f.write_str("[server exited]"),
            AttachOutcome::LostServer => f.write_str("[lost server]"),
            AttachOutcome::Terminated => f.write_str("[terminated]"),
            AttachOutcome::LostTty => f.write_str("[lost tty]"),
        }
    }
}

/// Errors from attaching. The text holds the whole cause, so there is no
/// `source()`.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// Terminal or socket I/O failed.
    #[error("i/o error: {0}")]
    Io(io::Error),
    /// The server sent something undecodable.
    #[error("protocol error: {0}")]
    Codec(CodecError),
    /// The server refused the request.
    #[error("{0}")]
    Server(String),
    /// Stdin or stdout is not a terminal, so there is nothing to attach.
    #[error("open terminal failed: not a terminal")]
    NotATerminal,
}

impl From<io::Error> for ClientError {
    fn from(error: io::Error) -> ClientError {
        ClientError::Io(error)
    }
}

impl From<CodecError> for ClientError {
    fn from(error: CodecError) -> ClientError {
        ClientError::Codec(error)
    }
}

/// Capacity of the queue between the socket reader task and the loop.
const SERVER_QUEUE: usize = 16;

/// How long a stop or the end of input waits for the teardown to reach the
/// terminal.
const STOP_GRACE: Duration = Duration::from_secs(1);

fn request(target: AttachTarget, terminal: HostTerminal) -> ClientMessage {
    match target {
        AttachTarget::New(new) => ClientMessage::NewSession(NewSession {
            attach: Some(terminal),
            ..new
        }),
        AttachTarget::Existing {
            target,
            environment,
        } => ClientMessage::AttachSession {
            target,
            terminal,
            environment,
        },
    }
}

/// Attaches the host terminal to a session over `stream`, whose handshake
/// must already be done, and runs until the attachment ends. The caller has
/// checked the terminal with [`require_terminal`](crate::require_terminal):
/// by the time there is a `stream`, a server is running. The server is told
/// `erase`, the terminal's erase character (`VERASE`), and reads it as the
/// Backspace key.
///
/// SIGTERM and SIGHUP end the attachment as [`AttachOutcome::Terminated`]
/// and [`AttachOutcome::LostTty`] rather than killing the process; the end
/// of input ends it as [`AttachOutcome::LostTty`] too. Raw mode is left on
/// every exit path, including those signals and panics, and the paint thread
/// writes the rest of the teardown on each of them unless the terminal has
/// stopped reading. Every write to the terminal goes through the paint
/// thread, which prints the outcome's exit line once the alternate screen is
/// left, and nothing on an error. The request is sent only once the terminal
/// has entered the alternate screen, so a terminal that cannot be written to
/// fails before the server starts a session. A stop or the end of input ends
/// the attachment within a second even if the terminal never reads again;
/// the paint thread, blocked in its write, then ends with the process.
///
/// # Errors
///
/// Fails if the signal handlers cannot be registered, the terminal cannot
/// enter raw mode or be written to, or the server refuses the request or
/// sends an undecodable message.
pub async fn attach(
    stream: UnixStream,
    target: AttachTarget,
    erase: u8,
) -> Result<AttachOutcome, ClientError> {
    // Registered before the first size read so a resize in between is not
    // lost, and before raw mode so SIGTERM and SIGHUP end the loop instead of
    // the process.
    let signals = HostSignals::register()?;
    // Dropped last, so raw mode is left only once the paint thread has been
    // joined or left behind.
    let _raw = TerminalGuard::enter()?;
    let size = host_size();
    let (events, watcher) = signals.spawn(size);
    let result = run_attached(
        stream,
        request(target, HostTerminal { size, erase }),
        tokio::io::stdin(),
        io::stdout(),
        events,
        STOP_GRACE,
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

/// Sends one message; `false` means the connection is closed. What the server
/// sent before that may still be unread.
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

/// Sends `messages` in order; `false` means the connection is closed, and the
/// rest are dropped.
async fn send_all<W: AsyncWrite + Unpin>(
    write: &mut W,
    messages: &[ClientMessage],
) -> Result<bool, ClientError> {
    for msg in messages {
        if !send(write, msg).await? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The message that sends `bytes` as typed, unless there are none.
fn typed(bytes: Vec<u8>) -> Vec<ClientMessage> {
    let taken = Taken {
        colors: None,
        input: bytes,
    };
    taken.messages()
}

/// Asks the terminal for its colours, unless it was asked not long ago.
fn ask_colors(answers: &mut ColorAnswers, renderer: &Renderer) {
    if answers.ask(Instant::now()) {
        renderer.ask_colors();
    }
}

/// Resolves at `deadline`, or never without one.
async fn reached(deadline: Option<Instant>) {
    match deadline {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// Handles one server message; `Some` ends the attachment.
///
/// `last_error` holds the latest error no later message has followed: an
/// error sets it and every other message clears it, so a session that ends
/// right after an error is reported with that error.
fn handle_server(
    msg: ServerMessage,
    renderer: &Renderer,
    last_error: &mut Option<String>,
) -> Option<AttachOutcome> {
    let error = last_error.take();
    match msg {
        ServerMessage::Frame(frame) => renderer.frame(frame),
        ServerMessage::Detached { reason } => {
            return Some(match reason {
                DetachReason::Requested { session } => AttachOutcome::Detached { session },
                DetachReason::SessionExited => match error {
                    Some(message) => AttachOutcome::SessionFailed { message },
                    None => AttachOutcome::SessionExited,
                },
                DetachReason::ServerExiting => AttachOutcome::ServerExiting,
            });
        }
        ServerMessage::HostModes {
            mouse,
            focus_events,
        } => renderer.host_modes(mouse, focus_events),
        ServerMessage::SetClipboard { text } => renderer.clipboard(text),
        ServerMessage::Title { title } => renderer.title(title),
        ServerMessage::Bell => renderer.bell(),
        ServerMessage::Notification {
            sequence,
            title,
            text,
        } => renderer.notification(sequence, &title, &text),
        // After attaching, an error does not end the attachment by itself;
        // it is kept only to explain a session that ends right after it (a
        // first pane that failed to start). Key-press failures, refused
        // typing included, are shown on screen by the server and never
        // arrive here.
        ServerMessage::Error { message } => {
            tracing::warn!(%message, "server reported a non-fatal error");
            *last_error = Some(message);
        }
        other => tracing::warn!(?other, "ignoring unexpected server message"),
    }
    None
}

/// Waits for the server to confirm the attachment; `false` means it went away
/// first.
async fn await_attached(reader: &mut ServerReader) -> Result<bool, ClientError> {
    match reader.next().await? {
        None => Ok(false),
        Some(ServerMessage::Attached { .. }) => Ok(true),
        Some(ServerMessage::Error { message }) => Err(ClientError::Server(message)),
        Some(other) => Err(ClientError::Server(format!(
            "unexpected reply to the attach request: {other:?}"
        ))),
    }
}

/// The testable core. Paints to `out` on its own thread, sends `request` on
/// `conn` once the thread has entered the alternate screen, and runs until
/// the attachment ends, by the server, by a stop in `events`, by the end of
/// `input` or by the terminal failing, then has the thread write the teardown.
/// `events` also carries host resizes.
///
/// After a stop or the end of `input` it waits at most `grace` for the
/// teardown and ignores a failure to write it. Otherwise it waits until the
/// teardown is written, unless a stop arrives meanwhile, and returns a failure
/// to write it as the error, unless the attachment already ended with one.
pub(crate) async fn run_attached<S, I, W>(
    conn: S,
    request: ClientMessage,
    input: I,
    out: W,
    events: HostEvents,
    grace: Duration,
) -> Result<AttachOutcome, ClientError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    I: AsyncRead + Unpin,
    W: Write + Send + 'static,
{
    let mut renderer = Renderer::spawn(out, grace)?;
    let HostEvents { size, stop } = events;
    let mut stop = std::pin::pin!(stopped(stop));
    let result = tokio::select! {
        result = request_and_run(conn, &request, input, size, &mut renderer) => result,
        outcome = &mut stop => Ok(outcome),
    };
    if let Ok(outcome @ (AttachOutcome::Terminated | AttachOutcome::LostTty)) = &result {
        renderer.close(CloseWait::Bounded, Some(outcome));
        return result;
    }
    renderer.close(CloseWait::Unbounded, result.as_ref().ok());
    tokio::select! {
        () = renderer.ended() => {}
        _ = &mut stop => return result,
    }
    match renderer.failure() {
        Some(failure) if result.is_ok() => Err(ClientError::Io(failure)),
        _ => result,
    }
}

/// The error for a paint thread that stopped painting on its own, which it
/// only does when writing to the terminal failed.
fn terminal_failed(renderer: &mut Renderer) -> ClientError {
    ClientError::Io(renderer.take_failure())
}

/// Sends `request` once the paint thread has entered the alternate screen,
/// then runs the attachment until it ends. A terminal that fails that first
/// write fails the attachment before the request goes out, so the server
/// never starts a session for a client that cannot show it. A request that
/// finds the connection closed is no error by itself: as in [`event_loop`],
/// what the server said before it closed decides.
async fn request_and_run<S, I>(
    conn: S,
    request: &ClientMessage,
    input: I,
    size: watch::Receiver<Size>,
    renderer: &mut Renderer,
) -> Result<AttachOutcome, ClientError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    I: AsyncRead + Unpin,
{
    if !renderer.entered().await {
        renderer.stopped_painting().await;
        return Err(terminal_failed(renderer));
    }
    let (read, mut write) = tokio::io::split(conn);
    send(&mut write, request).await?;
    event_loop(ServerReader::spawn(read), write, input, size, renderer).await
}

/// Runs the attachment over the connection's two directions until it ends.
///
/// A message that finds the connection closed ends the sending, not the
/// attachment: what the server said before it closed is still read, and its
/// `Detached` or the end of the stream gives the outcome.
async fn event_loop<W, I>(
    mut reader: ServerReader,
    mut write: W,
    mut input: I,
    mut size: watch::Receiver<Size>,
    renderer: &mut Renderer,
) -> Result<AttachOutcome, ClientError>
where
    W: AsyncWrite + Unpin,
    I: AsyncRead + Unpin,
{
    let attached = tokio::select! {
        attached = await_attached(&mut reader) => attached?,
        () = renderer.stopped_painting() => return Err(terminal_failed(renderer)),
    };
    if !attached {
        return Ok(AttachOutcome::LostServer);
    }
    let mut last_error = None;
    let mut answers = ColorAnswers::default();
    ask_colors(&mut answers, renderer);
    let mut buf = [0u8; 4096];
    let mut resizes_open = true;
    let mut sending = true;
    loop {
        let outgoing = tokio::select! {
            msg = reader.next() => match msg? {
                None => return Ok(AttachOutcome::LostServer),
                Some(msg) => {
                    if let Some(outcome) = handle_server(msg, renderer, &mut last_error) {
                        return Ok(outcome);
                    }
                    continue;
                }
            },
            n = input.read(&mut buf), if sending => match n? {
                // What was held goes out first; the next read ends here again.
                0 => match typed(answers.release()) {
                    held if held.is_empty() => return Ok(AttachOutcome::LostTty),
                    held => held,
                },
                n => answers.take(&buf[..n], Instant::now()).messages(),
            },
            () = reached(answers.held_until()), if sending => typed(answers.release()),
            changed = size.changed(), if sending && resizes_open => if changed.is_ok() {
                ask_colors(&mut answers, renderer);
                vec![ClientMessage::Resize(*size.borrow_and_update())]
            } else {
                resizes_open = false;
                continue;
            },
            () = renderer.stopped_painting() => return Err(terminal_failed(renderer)),
        };
        sending = tokio::select! {
            sent = send_all(&mut write, &outgoing) => sent?,
            () = renderer.stopped_painting() => return Err(terminal_failed(renderer)),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer::COLOR_QUERY;
    use crate::renderer::test_terminal::{Probe, TestTerminal};
    use flummux_protocol::{
        Cell, CellRun, Cursor, CursorStyle, DetachReason, FrameUpdate, HostColors, MouseReport,
        NotificationSequence, TermModes, read_message, write_message,
    };
    use std::future::Future;
    use std::pin::Pin;
    use std::task::{Context, Poll};
    use tokio::io::{AsyncWriteExt, DuplexStream, ReadBuf};
    use tokio::sync::{oneshot, watch};

    mod closed_connection;

    /// Long enough that a test never sees it run out.
    const GRACE: Duration = Duration::from_secs(10);

    struct Run {
        result: Result<AttachOutcome, ClientError>,
        out: String,
        seen: Vec<ClientMessage>,
        writer_dropped: bool,
    }

    impl Run {
        /// What a run left behind, read from its terminal's probe once the
        /// client has returned.
        fn new(
            (result, seen): (Result<AttachOutcome, ClientError>, Vec<ClientMessage>),
            probe: &Probe,
        ) -> Run {
            Run {
                result,
                out: probe.output(),
                seen,
                writer_dropped: probe.writer_dropped(),
            }
        }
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
                style: CursorStyle::default(),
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

    /// The request every test client sends.
    fn attach_request() -> ClientMessage {
        let size = Size::new(80, 24);
        request(
            AttachTarget::Existing {
                target: None,
                environment: ClientEnvironment::default(),
            },
            HostTerminal { size, erase: 0x7f },
        )
    }

    #[test]
    fn a_new_session_is_asked_for_at_the_terminals_size_and_attached() {
        let asked = NewSession {
            name: Some("work".to_owned()),
            reuse: true,
            print: Some("#S".to_owned()),
            ..NewSession::default()
        };
        let terminal = HostTerminal {
            size: Size::new(132, 50),
            erase: 0x08,
        };
        let sent = request(AttachTarget::New(asked.clone()), terminal);
        let expected = NewSession {
            attach: Some(terminal),
            ..asked
        };
        assert_eq!(sent, ClientMessage::NewSession(expected));
    }

    #[test]
    fn an_attach_sends_the_clients_environment() {
        let environment = ClientEnvironment::read(|name| Some(name.into()));
        let terminal = HostTerminal {
            size: Size::new(80, 24),
            erase: 0x7f,
        };
        let target = AttachTarget::Existing {
            target: None,
            environment: environment.clone(),
        };
        let expected = ClientMessage::AttachSession {
            target: None,
            terminal,
            environment,
        };
        assert_eq!(request(target, terminal), expected);
    }

    /// When a scripted server starts.
    #[derive(Clone, Copy)]
    enum Start {
        /// Once it has read the client's request, which must come first.
        AfterRequest,
        /// At once, so it sees the request, if any, itself.
        AtOnce,
    }

    /// The client side of a scripted run.
    struct Client {
        start: Start,
        terminal: TestTerminal,
        grace: Duration,
        input: &'static [u8],
        input_ends: bool,
        resizes: Vec<Size>,
    }

    impl Client {
        /// A client painting to `terminal` with a grace that never runs out,
        /// with no resizes and an input that stays open and silent, whose
        /// server starts after the request.
        fn on(terminal: TestTerminal) -> Client {
            Client {
                start: Start::AfterRequest,
                terminal,
                grace: GRACE,
                input: b"",
                input_ends: false,
                resizes: Vec::new(),
            }
        }

        fn grace(self, grace: Duration) -> Client {
            Client { grace, ..self }
        }

        fn input(self, input: &'static [u8]) -> Client {
            Client { input, ..self }
        }

        /// Has the input end after its bytes.
        fn input_ends(self) -> Client {
            Client {
                input_ends: true,
                ..self
            }
        }

        fn resizes(self, resizes: &[Size]) -> Client {
            Client {
                resizes: resizes.to_vec(),
                ..self
            }
        }

        fn at_once(self) -> Client {
            Client {
                start: Start::AtOnce,
                ..self
            }
        }
    }

    /// Runs `client` against a scripted server. The script returns what it
    /// saw from the client; dropping the stream afterwards is the EOF case.
    ///
    /// The script also gets the stop sender, so it can end the attachment the
    /// way a host signal does; dropping it unsent means no signal arrives.
    async fn drive_on<F, Fut>(
        client: Client,
        script: F,
    ) -> (Result<AttachOutcome, ClientError>, Vec<ClientMessage>)
    where
        F: FnOnce(DuplexStream, oneshot::Sender<AttachOutcome>) -> Fut,
        Fut: Future<Output = Vec<ClientMessage>>,
    {
        let Client {
            start,
            terminal,
            grace,
            input,
            input_ends,
            resizes,
        } = client;
        let (mut typist, keys) = tokio::io::duplex(64);
        typist.write_all(input).await.unwrap();
        let _typist = (!input_ends).then_some(typist);
        let (client, mut server) = tokio::io::duplex(64 * 1024);
        let (tx, size) = watch::channel(Size::new(80, 24));
        for resize in resizes {
            tx.send(resize).unwrap();
        }
        drop(tx);
        let (stop_tx, stop_rx) = oneshot::channel();
        let events = HostEvents {
            size,
            stop: stop_rx,
        };
        let serve = async move {
            if let Start::AfterRequest = start {
                let sent = read_message(&mut server).await.unwrap();
                assert_eq!(sent, Some(attach_request()));
            }
            script(server, stop_tx).await
        };
        let both = async {
            tokio::join!(
                run_attached(client, attach_request(), keys, terminal, events, grace),
                serve
            )
        };
        tokio::time::timeout(Duration::from_secs(10), both)
            .await
            .expect("attach loop hung")
    }

    /// [`drive_on`] a terminal that takes every write, with a grace that
    /// never runs out.
    async fn drive<F, Fut>(input: &'static [u8], resizes: &[Size], script: F) -> Run
    where
        F: FnOnce(DuplexStream, oneshot::Sender<AttachOutcome>) -> Fut,
        Fut: Future<Output = Vec<ClientMessage>>,
    {
        let (terminal, probe) = TestTerminal::open();
        Run::new(
            drive_on(Client::on(terminal).input(input).resizes(resizes), script).await,
            &probe,
        )
    }

    /// Runs the client against a server that sends `msgs` and then hangs up.
    async fn drive_script(msgs: Vec<ServerMessage>) -> Run {
        drive(b"", &[], |mut s, _stop| async move {
            send(&mut s, &msgs).await;
            Vec::new()
        })
        .await
    }

    /// Runs the client against a server that attaches, sends each of
    /// `painted` once the terminal has taken the write for the one before,
    /// then sends `last` and hangs up. Every message in `painted` must make
    /// the paint thread write something: one that changes nothing makes no
    /// write call, and the wait for it never ends.
    async fn drive_painted(painted: Vec<ServerMessage>, last: Vec<ServerMessage>) -> Run {
        let (terminal, mut probe) = TestTerminal::open();
        let waits = &mut probe;
        let ran = drive_on(Client::on(terminal), |mut s, _stop| async move {
            send(&mut s, &[attached()]).await;
            for (n, msg) in painted.into_iter().enumerate() {
                send(&mut s, &[msg]).await;
                waits.written(n + 2).await;
            }
            send(&mut s, &last).await;
            Vec::new()
        })
        .await;
        Run::new(ran, &probe)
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

    /// The forwarded input proves the client is past the reply wait, and the
    /// terminal taking a second write proves the frame was painted before the
    /// stop.
    #[tokio::test]
    async fn a_stop_signal_ends_a_live_attachment_and_resets_modes() {
        for outcome in [AttachOutcome::Terminated, AttachOutcome::LostTty] {
            let signal = outcome.clone();
            let (terminal, mut probe) = TestTerminal::open();
            let waits = &mut probe;
            let ran = drive_on(Client::on(terminal).input(b"x"), |mut s, stop| async move {
                send(&mut s, &[attached(), hi_frame()]).await;
                let mut seen = read_until(&mut s, |m| !m.is_empty()).await;
                waits.written(2).await;
                stop.send(signal).unwrap();
                seen.extend(until_closed(&mut s).await);
                seen
            })
            .await;
            let run = Run::new(ran, &probe);
            assert_eq!(run.result.unwrap(), outcome);
            assert_eq!(run.seen, [ClientMessage::Input(b"x".to_vec())]);
            let (painted, reset) = (run.out.find("hi"), run.out.find("\x1b[?2004l"));
            assert!(painted.is_some() && painted < reset, "{:?}", run.out);
        }
    }

    /// Regression for #75: the paint used to block the loop.
    #[tokio::test]
    async fn input_and_detach_still_flow_while_the_terminal_is_blocked() {
        let (terminal, mut probe) = TestTerminal::gated_at(1);
        let gate = &mut probe;
        let ran = drive_on(
            Client::on(terminal).input(b"x"),
            |mut s, _stop| async move {
                send(&mut s, &[attached(), hi_frame()]).await;
                gate.blocked().await;
                let mut seen = read_until(&mut s, |m| !m.is_empty()).await;
                send(&mut s, &[detach()]).await;
                seen.extend(until_closed(&mut s).await);
                gate.release();
                seen
            },
        )
        .await;
        let run = Run::new(ran, &probe);
        assert_eq!(run.seen, [ClientMessage::Input(b"x".to_vec())]);
        assert_eq!(
            run.result.unwrap(),
            AttachOutcome::Detached {
                session: "0".into()
            }
        );
        assert!(
            run.out.ends_with("[detached (from session 0)]\r\n"),
            "{:?}",
            run.out
        );
    }

    #[tokio::test]
    async fn a_stop_signal_leaves_at_once_while_the_terminal_is_blocked() {
        let (terminal, mut probe) = TestTerminal::gated_at(1);
        let gate = &mut probe;
        let (result, seen) = drive_on(
            Client::on(terminal).grace(Duration::ZERO).input(b"x"),
            |mut s, stop| async move {
                send(&mut s, &[attached(), hi_frame()]).await;
                gate.blocked().await;
                let mut seen = read_until(&mut s, |m| !m.is_empty()).await;
                stop.send(AttachOutcome::Terminated).unwrap();
                seen.extend(until_closed(&mut s).await);
                seen
            },
        )
        .await;
        assert_eq!(seen, [ClientMessage::Input(b"x".to_vec())]);
        assert_eq!(result.unwrap(), AttachOutcome::Terminated);
        assert!(!probe.writer_dropped());
        probe.release();
        probe.released_writer().await;
    }

    /// Runs `client` against a server that attaches it and never ends the
    /// attachment itself, with input that ends after the client's bytes.
    async fn drive_input_end(
        client: Client,
    ) -> (Result<AttachOutcome, ClientError>, Vec<ClientMessage>) {
        drive_on(client.input_ends(), |mut s, _stop| async move {
            send(&mut s, &[attached()]).await;
            until_closed(&mut s).await
        })
        .await
    }

    /// Regression for #253: the client stayed up with a dead keyboard.
    #[tokio::test]
    async fn the_end_of_input_ends_the_attachment_after_the_last_bytes() {
        let (terminal, probe) = TestTerminal::open();
        let ran = drive_input_end(Client::on(terminal).input(b"x")).await;
        let run = Run::new(ran, &probe);
        assert_eq!(run.result.unwrap(), AttachOutcome::LostTty);
        assert_eq!(run.seen, [ClientMessage::Input(b"x".to_vec())]);
        assert!(
            run.out.ends_with("\x1b[?1049l\x1b[?25h[lost tty]\r\n"),
            "{:?}",
            run.out
        );
    }

    /// The terminal has gone, so its failing to take the teardown is no news.
    #[tokio::test]
    async fn the_end_of_input_is_the_outcome_even_if_the_teardown_fails() {
        let (terminal, _probe) = TestTerminal::failing_from(1);
        let (result, _) = drive_input_end(Client::on(terminal)).await;
        assert_eq!(result.unwrap(), AttachOutcome::LostTty);
    }

    #[tokio::test]
    async fn the_end_of_input_leaves_at_once_while_the_terminal_is_blocked() {
        let (terminal, mut probe) = TestTerminal::gated_at(1);
        let (result, _) = drive_input_end(Client::on(terminal).grace(Duration::ZERO)).await;
        assert_eq!(result.unwrap(), AttachOutcome::LostTty);
        assert!(!probe.writer_dropped());
        probe.release();
        probe.released_writer().await;
    }

    /// Checks that the attachment ended with the terminal's `BrokenPipe` and
    /// dropped the terminal.
    fn assert_ended_on_broken_pipe(run: &Run) {
        assert!(
            matches!(run.result, Err(ClientError::Io(ref e)) if e.kind() == io::ErrorKind::BrokenPipe),
            "{:?}",
            run.result
        );
        assert!(run.writer_dropped);
    }

    /// The server never sees the request, so it starts no session for a
    /// client that cannot show it.
    #[tokio::test]
    async fn a_closed_terminal_fails_before_the_request_is_sent() {
        let (terminal, probe) = TestTerminal::failing();
        let ran = drive_on(Client::on(terminal).at_once(), |mut s, _stop| async move {
            until_closed(&mut s).await
        })
        .await;
        let run = Run::new(ran, &probe);
        assert_ended_on_broken_pipe(&run);
        assert_eq!(run.seen, []);
    }

    #[tokio::test]
    async fn a_failed_teardown_write_is_returned_as_the_error() {
        let (terminal, probe) = TestTerminal::failing_from(1);
        let ran = drive_on(Client::on(terminal), |mut s, _stop| async move {
            send(&mut s, &[attached(), detach()]).await;
            until_closed(&mut s).await
        })
        .await;
        assert_ended_on_broken_pipe(&Run::new(ran, &probe));
    }

    /// The connection closes while the terminal is still blocked in the write
    /// that would restore it, so no input reaches a session the client has
    /// stopped showing.
    #[tokio::test]
    async fn a_failed_paint_ends_the_attachment_before_the_terminal_is_restored() {
        let (terminal, mut probe) = TestTerminal::failing_at_then_gated(1);
        let gate = &mut probe;
        let ran = drive_on(Client::on(terminal), |mut s, _stop| async move {
            send(&mut s, &[attached(), hi_frame()]).await;
            gate.blocked().await;
            let seen = until_closed(&mut s).await;
            gate.release();
            seen
        })
        .await;
        assert_ended_on_broken_pipe(&Run::new(ran, &probe));
    }

    #[tokio::test]
    async fn a_stop_while_entering_the_alternate_screen_sends_no_request() {
        let (terminal, mut probe) = TestTerminal::gated();
        let gate = &mut probe;
        let (result, seen) = drive_on(
            Client::on(terminal)
                .grace(Duration::ZERO)
                .input(b"x")
                .at_once(),
            |mut s, stop| async move {
                gate.blocked().await;
                stop.send(AttachOutcome::Terminated).unwrap();
                until_closed(&mut s).await
            },
        )
        .await;
        assert_eq!(result.unwrap(), AttachOutcome::Terminated);
        assert_eq!(seen, []);
        probe.release();
        probe.released_writer().await;
    }

    #[tokio::test]
    async fn the_paint_thread_is_joined_on_every_exit_path() {
        let refusal = ServerMessage::Error {
            message: "no sessions".into(),
        };
        let session_exit = ServerMessage::Detached {
            reason: DetachReason::SessionExited,
        };
        for script in [
            vec![attached(), detach()],
            vec![attached(), session_exit],
            vec![attached()],
            vec![refusal],
        ] {
            let run = drive_script(script).await;
            assert!(run.writer_dropped, "{:?}", run.result);
        }
        let stopped = drive(b"", &[], |mut s, stop| async move {
            stop.send(AttachOutcome::Terminated).unwrap();
            until_closed(&mut s).await
        })
        .await;
        assert!(stopped.writer_dropped);
    }

    #[tokio::test]
    async fn the_exit_line_follows_the_teardown() {
        let run = drive_script(vec![attached(), detach()]).await;
        assert!(run.out.starts_with("\x1b[?1049h"), "{:?}", run.out);
        assert!(
            run.out
                .ends_with("\x1b[?1049l\x1b[?25h[detached (from session 0)]\r\n"),
            "{:?}",
            run.out
        );
        let err = drive_script(vec![ServerMessage::Error {
            message: "no sessions".into(),
        }])
        .await;
        assert!(err.out.ends_with("\x1b[?1049l\x1b[?25h"), "{:?}", err.out);
    }

    /// A connection that reports through `pending` the first time a write
    /// returns `Pending` after a flush, so after the request has been sent.
    struct SignalsPendingWrite {
        inner: DuplexStream,
        pending: Option<oneshot::Sender<()>>,
        flushed: bool,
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
                && self.flushed
                && let Some(pending) = self.pending.take()
            {
                let _ = pending.send(());
            }
            polled
        }

        fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            let polled = Pin::new(&mut self.inner).poll_flush(cx);
            self.flushed |= polled.is_ready();
            polled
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
            flushed: false,
        };
        let (stop_tx, stop_rx) = oneshot::channel();
        let (_size_tx, size) = watch::channel(Size::new(80, 24));
        let events = HostEvents {
            size,
            stop: stop_rx,
        };
        let (terminal, _probe) = TestTerminal::open();
        let script = async {
            let sent = read_message(&mut server).await.unwrap();
            assert_eq!(sent, Some(attach_request()));
            send(&mut server, &[attached()]).await;
            pending_rx
                .await
                .expect("the client never blocked on a write");
            stop_tx.send(AttachOutcome::Terminated).unwrap();
        };
        let both = async {
            tokio::join!(
                run_attached(
                    client,
                    attach_request(),
                    &b"xxxxxxxx"[..],
                    terminal,
                    events,
                    GRACE
                ),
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
        detach_from("0")
    }

    fn detach_from(session: &str) -> ServerMessage {
        ServerMessage::Detached {
            reason: DetachReason::Requested {
                session: session.into(),
            },
        }
    }

    fn attached() -> ServerMessage {
        ServerMessage::Attached { name: "0".into() }
    }

    #[tokio::test]
    async fn a_bell_from_the_server_rings_the_host() {
        let run = drive_painted(vec![ServerMessage::Bell], vec![detach()]).await;
        assert_eq!(run.out.matches('\x07').count(), 1, "{:?}", run.out);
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

    #[tokio::test]
    async fn the_terminals_colours_go_to_the_server_before_what_is_typed_after_them() {
        let run = drive(
            b"\x1b]11;rgb:12/34/56\x07x",
            &[],
            |mut s, _stop| async move { serve_until(&mut s, |m| input_len(m) >= 1).await },
        )
        .await;
        let colors = HostColors {
            fg: None,
            bg: Some([0x12, 0x34, 0x56]),
        };
        let typed = ClientMessage::Input(b"x".to_vec());
        assert_eq!(run.seen, [ClientMessage::HostColors(colors), typed]);
    }

    #[tokio::test]
    async fn the_terminal_is_asked_for_its_colours_once_attached_and_not_before() {
        let run = drive_painted(vec![hi_frame(), ServerMessage::Bell], vec![detach()]).await;
        assert_eq!(run.out.matches(COLOR_QUERY).count(), 1, "{:?}", run.out);
        let asked = run.out.find(COLOR_QUERY);
        assert!(run.out.find("\x1b[?1049h") < asked, "{:?}", run.out);
        assert!(asked < run.out.find("hi"), "{:?}", run.out);

        let message = "no".into();
        let refused = drive_script(vec![ServerMessage::Error { message }]).await;
        assert!(!refused.out.contains(COLOR_QUERY), "{:?}", refused.out);
    }

    /// How many times the terminal is asked for its colours if it is resized
    /// `wait` after the first time. The clock must be paused.
    async fn queries_after_a_resize(wait: Duration) -> usize {
        let (client, mut server) = tokio::io::duplex(64 * 1024);
        let (resize, size) = watch::channel(Size::new(80, 24));
        let (_stop, stop) = oneshot::channel();
        let events = HostEvents { size, stop };
        let (terminal, mut probe) = TestTerminal::open();
        let waits = &mut probe;
        let (_typist, keys) = tokio::io::duplex(64);
        let script = async {
            send(&mut server, &[attached(), hi_frame()]).await;
            waits.written(2).await;
            tokio::time::advance(wait).await;
            resize.send(Size::new(100, 40)).unwrap();
            read_until(&mut server, |m| m.len() == 2).await;
            send(&mut server, &[hi_frame()]).await;
            waits.written(3).await;
            send(&mut server, &[detach()]).await;
        };
        let run = run_attached(client, attach_request(), keys, terminal, events, GRACE);
        let (result, ()) = tokio::join!(run, script);
        assert!(matches!(result, Ok(AttachOutcome::Detached { .. })));
        probe.output().matches(COLOR_QUERY).count()
    }

    #[tokio::test(start_paused = true)]
    async fn a_resize_just_after_attaching_does_not_ask_again() {
        assert_eq!(queries_after_a_resize(Duration::ZERO).await, 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_resize_long_after_the_last_query_asks_again() {
        assert_eq!(queries_after_a_resize(Duration::from_secs(31)).await, 2);
    }

    /// The terminal never answers, so the client itself must let the key go.
    #[tokio::test]
    async fn a_held_escape_reaches_the_server_by_itself() {
        let run = drive(b"\x1b", &[], |mut s, _stop| async move {
            serve_until(&mut s, |m| input_len(m) >= 1).await
        })
        .await;
        assert_eq!(run.seen, [ClientMessage::Input(b"\x1b".to_vec())]);
    }

    #[tokio::test]
    async fn a_held_escape_is_sent_when_the_input_ends() {
        let (terminal, _probe) = TestTerminal::open();
        let (result, seen) = drive_input_end(Client::on(terminal).input(b"\x1b")).await;
        assert_eq!(result.unwrap(), AttachOutcome::LostTty);
        assert_eq!(seen, [ClientMessage::Input(b"\x1b".to_vec())]);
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
    async fn the_exit_line_names_the_session_the_server_gives() {
        let run = drive_script(vec![attached(), detach_from("there")]).await;
        let line = "[detached (from session there)]\r\n";
        assert!(run.out.ends_with(line), "{:?}", run.out);
    }

    #[tokio::test]
    async fn session_exit_and_server_exit_are_distinguished() {
        for (reason, expected) in [
            (DetachReason::SessionExited, AttachOutcome::SessionExited),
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

    /// The frame is painted after the error, and the detach after it is
    /// still seen, so the error did not end the attachment.
    #[tokio::test]
    async fn error_after_attach_is_not_fatal() {
        let error = ServerMessage::Error {
            message: "pane busy".into(),
        };
        let (terminal, mut probe) = TestTerminal::open();
        let waits = &mut probe;
        let ran = drive_on(Client::on(terminal), |mut s, _stop| async move {
            send(&mut s, &[attached(), error, hi_frame()]).await;
            waits.written(2).await;
            send(&mut s, &[detach()]).await;
            Vec::new()
        })
        .await;
        let run = Run::new(ran, &probe);
        assert!(run.out.contains("hi"), "{:?}", run.out);
        assert!(matches!(run.result, Ok(AttachOutcome::Detached { .. })));
    }

    #[tokio::test]
    async fn an_error_just_before_the_session_exits_is_the_outcome() {
        let error = ServerMessage::Error {
            message: "%0 did not start: no such file".into(),
        };
        let exit = ServerMessage::Detached {
            reason: DetachReason::SessionExited,
        };
        let run = drive_script(vec![attached(), error, exit]).await;
        assert!(matches!(
            run.result,
            Ok(AttachOutcome::SessionFailed { ref message })
                if message == "%0 did not start: no such file"
        ));
        assert!(
            run.out
                .contains("[exited: %0 did not start: no such file]\r\n"),
            "{:?}",
            run.out
        );
    }

    #[tokio::test]
    async fn an_error_followed_by_a_frame_is_not_the_reason_the_session_exits() {
        let error = ServerMessage::Error {
            message: "pane busy".into(),
        };
        let exit = ServerMessage::Detached {
            reason: DetachReason::SessionExited,
        };
        let run = drive_script(vec![attached(), error, hi_frame(), exit]).await;
        assert!(matches!(run.result, Ok(AttachOutcome::SessionExited)));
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
        let run = drive_painted(vec![host(MouseReport::Drag), hi_frame()], vec![]).await;
        let enable = run.out.find("\x1b[?1000h\x1b[?1002h\x1b[?1006h");
        let teardown = run
            .out
            .rfind("\x1b[?1006l\x1b[?1003l\x1b[?1002l\x1b[?1000l");
        assert!(enable.is_some(), "{:?}", run.out);
        assert!(teardown > enable, "{:?}", run.out);
        let switched = vec![host(MouseReport::Drag), host(MouseReport::Off)];
        let off = drive_painted(switched, vec![detach()]).await;
        assert_eq!(off.out.matches("\x1b[?1000l").count(), 2, "{:?}", off.out);
        let never = drive_script(vec![attached(), host(MouseReport::Off), detach()]).await;
        assert!(!never.out.contains("\x1b[?1000h"), "{:?}", never.out);
    }

    #[tokio::test]
    async fn focus_events_on_writes_enable_and_teardown_disables() {
        let host = |focus_events| ServerMessage::HostModes {
            mouse: MouseReport::Off,
            focus_events,
        };
        let run = drive_painted(vec![host(true), hi_frame()], vec![]).await;
        let enable = run.out.find("\x1b[?1004h");
        let teardown = run.out.rfind("\x1b[?1004l");
        assert!(enable.is_some(), "{:?}", run.out);
        assert!(teardown > enable, "{:?}", run.out);
        let off = drive_painted(vec![host(true), host(false)], vec![detach()]).await;
        assert_eq!(off.out.matches("\x1b[?1004l").count(), 2, "{:?}", off.out);
        let never = drive_script(vec![attached(), host(false), detach()]).await;
        assert!(!never.out.contains("\x1b[?1004h"), "{:?}", never.out);
    }

    #[tokio::test]
    async fn a_clipboard_from_the_server_is_written_as_osc_52() {
        let clipboard = ServerMessage::SetClipboard { text: "hi".into() };
        let run = drive_painted(vec![clipboard, hi_frame()], vec![detach()]).await;
        let written = run.out.find("\x1b]52;c;aGk=\x07");
        assert!(written.is_some(), "{:?}", run.out);
        assert!(written < run.out.find("hi"), "{:?}", run.out);
    }

    #[tokio::test]
    async fn a_notification_from_the_server_reaches_the_host() {
        let notification = ServerMessage::Notification {
            sequence: NotificationSequence::Osc777,
            title: "t".into(),
            text: "hi".into(),
        };
        let run = drive_painted(vec![notification], vec![detach()]).await;
        let written = "\x1b]777;notify;t;hi\x1b\\";
        assert_eq!(run.out.matches(written).count(), 1, "{:?}", run.out);
    }

    #[tokio::test]
    async fn a_title_is_written_and_the_hosts_is_restored_on_exit() {
        let title = ServerMessage::Title { title: "t".into() };
        let run = drive_painted(vec![title, hi_frame()], vec![detach()]).await;
        let saved = run.out.find("\x1b[22;0t");
        let set = run.out.find("\x1b]0;t\x07");
        let restored = run.out.rfind("\x1b[23;0t");
        assert!(saved.is_some() && set > saved, "{:?}", run.out);
        assert!(restored > set, "{:?}", run.out);
        let never = drive_painted(vec![hi_frame()], vec![detach()]).await;
        assert!(!never.out.contains("\x1b[22;0t"), "{:?}", never.out);
        assert!(!never.out.contains("\x1b[23;0t"), "{:?}", never.out);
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
        assert_eq!(shown(AttachOutcome::SessionExited), "[exited]");
        assert_eq!(shown(AttachOutcome::ServerExiting), "[server exited]");
        assert_eq!(shown(AttachOutcome::LostServer), "[lost server]");
        assert_eq!(shown(AttachOutcome::Terminated), "[terminated]");
        assert_eq!(shown(AttachOutcome::LostTty), "[lost tty]");
    }
}
