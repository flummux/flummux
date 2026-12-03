//! Pane processes on PTYs, with one reader and one writer task per pane.

use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;
use std::process::ExitStatus;
use std::time::Duration;

use flummux_protocol::Size;
use flummux_pty::{ForegroundProbe, PtyCommand, PtyReader, PtySize, PtyWriter};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Child;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, timeout, timeout_at};

use crate::model::PaneId;

/// The largest chunk of output sent in one [`PaneEvent::Output`].
const MAX_CHUNK: usize = 64 * 1024;
/// How many requests may queue for a pane before senders wait.
const REQUEST_QUEUE: usize = 256;
/// How long to keep collecting output after the pane's process has exited, for
/// a descendant that still holds the slave open.
const EXIT_DRAIN: Duration = Duration::from_millis(250);
/// How long a pane's process gets to react to the hang-up once its handle is
/// dropped, before it is killed.
const TEARDOWN_GRACE: Duration = Duration::from_secs(1);

/// What to run in a pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SpawnSpec {
    /// The program followed by its arguments. Must not be empty.
    pub(crate) argv: Vec<String>,
    /// The working directory, or the server's when `None`.
    pub(crate) cwd: Option<PathBuf>,
    /// Variables added to the inherited environment.
    pub(crate) env: Vec<(String, String)>,
}

impl SpawnSpec {
    /// Refuses a spec no spawner can start.
    ///
    /// # Errors
    ///
    /// [`SpawnError::EmptyCommand`] when `argv` is empty.
    pub(crate) fn check(&self) -> Result<(), SpawnError> {
        if self.argv.is_empty() {
            return Err(SpawnError::EmptyCommand);
        }
        Ok(())
    }
}

/// An instruction for a running pane.
///
/// Queue discipline: the state loop must only ever `try_send` on a pane's
/// request queue, never `.await` a send. The reader task can be blocked on the
/// state inbox while the loop is busy, and the writer on a child that is not
/// reading; an awaited send from the loop could close that cycle and stall the
/// whole server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PaneRequest {
    /// Bytes to type into the pane.
    Write(Vec<u8>),
    /// Change the pane's terminal size.
    Resize(Size),
}

/// Names the process in a pane's foreground. A trait so state tests can say
/// what a pane is running.
pub(crate) trait ProcessProbe: Send + fmt::Debug {
    /// The name of the foreground process group's leader, or `None` when it
    /// cannot be read.
    fn command(&self) -> Option<String>;
}

impl ProcessProbe for ForegroundProbe {
    fn command(&self) -> Option<String> {
        ForegroundProbe::command(self)
    }
}

/// The way to talk to a running pane. Dropping it ends the pane: the master
/// closes, which hangs up the child, and a child that ignores the hang-up is
/// killed after [`TEARDOWN_GRACE`].
#[derive(Debug)]
pub(crate) struct PaneHandle {
    /// Requests for the pane's writer task. Use `try_send` only (see
    /// [`PaneRequest`]).
    pub(crate) tx: mpsc::Sender<PaneRequest>,
    /// Names the process the pane is running.
    pub(crate) probe: Box<dyn ProcessProbe>,
    /// Dropped with the handle. The writer watches it separately from the
    /// queue, because it may be stuck writing to a child that is not reading
    /// and so never get to see the queue close.
    _alive: oneshot::Sender<()>,
}

impl PaneHandle {
    /// A handle that sends requests on `tx` and asks `probe` what the pane
    /// runs. Also returns the receiver that resolves (with an error) when the
    /// handle drops, for the writer task.
    pub(crate) fn new(
        tx: mpsc::Sender<PaneRequest>,
        probe: Box<dyn ProcessProbe>,
    ) -> (PaneHandle, oneshot::Receiver<()>) {
        let (alive_tx, alive_rx) = oneshot::channel();
        (
            PaneHandle {
                tx,
                probe,
                _alive: alive_tx,
            },
            alive_rx,
        )
    }
}

/// Something a pane reports back.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PaneEvent {
    /// The pane printed these bytes.
    Output {
        /// The pane that printed.
        pane: PaneId,
        /// At most 64 KiB of output.
        bytes: Vec<u8>,
    },
    /// The pane's process is gone. Sent exactly once, after all output.
    Exited {
        /// The pane that ended.
        pane: PaneId,
    },
}

/// Why a pane could not be started.
#[derive(Debug, thiserror::Error)]
pub enum SpawnError {
    /// The command's `argv` was empty.
    #[error("the command to run is empty")]
    EmptyCommand,
    /// The PTY could not be set up or the program could not start.
    #[error("cannot start the pane's process")]
    Pty(#[source] flummux_pty::PtyError),
}

/// Starts pane processes. A trait so state tests can run without real PTYs.
pub(crate) trait PaneSpawner: Send {
    /// Starts `spec` as pane `pane` at `size`.
    ///
    /// # Errors
    ///
    /// [`SpawnError`] if the command is empty or cannot be started.
    fn spawn(
        &mut self,
        pane: PaneId,
        spec: SpawnSpec,
        size: Size,
    ) -> Result<PaneHandle, SpawnError>;
}

/// Spawns panes on real PTYs and reports their output on one channel.
#[derive(Debug)]
pub(crate) struct PtySpawner {
    events: mpsc::Sender<PaneEvent>,
}

impl PtySpawner {
    /// A spawner whose panes send their events to `events`.
    pub(crate) fn new(events: mpsc::Sender<PaneEvent>) -> Self {
        Self { events }
    }
}

fn pty_size(size: Size) -> PtySize {
    PtySize {
        cols: size.cols,
        rows: size.rows,
    }
}

impl PaneSpawner for PtySpawner {
    fn spawn(
        &mut self,
        pane: PaneId,
        spec: SpawnSpec,
        size: Size,
    ) -> Result<PaneHandle, SpawnError> {
        spec.check()?;
        let command = PtyCommand {
            argv: spec.argv.into_iter().map(OsString::from).collect(),
            cwd: spec.cwd,
            env: spec
                .env
                .into_iter()
                .map(|(k, v)| (OsString::from(k), OsString::from(v)))
                .collect(),
            clear_env: false,
        };
        let (pty, child) = flummux_pty::spawn(&command, pty_size(size)).map_err(SpawnError::Pty)?;
        let probe = Box::new(pty.foreground());
        let (reader, writer) = pty.split();
        let (tx, rx) = mpsc::channel(REQUEST_QUEUE);
        let (hangup_tx, hangup_rx) = oneshot::channel();
        let (handle, alive_rx) = PaneHandle::new(tx, probe);
        tokio::spawn(write_task(writer, rx, alive_rx, hangup_tx));
        tokio::spawn(read_task(
            pane,
            reader,
            child,
            self.events.clone(),
            hangup_rx,
        ));
        Ok(handle)
    }
}

/// What the write task needs from a pane's input side. A trait only so tests
/// can stall a write at a known point; production has one implementation.
trait PaneWriter: Send {
    /// Writes all of `bytes`, waiting while the child is not reading.
    fn write_all(&mut self, bytes: &[u8]) -> impl Future<Output = Result<(), String>> + Send;
    /// Changes the terminal size.
    fn resize(&self, size: PtySize) -> Result<(), String>;
}

impl PaneWriter for PtyWriter {
    async fn write_all(&mut self, bytes: &[u8]) -> Result<(), String> {
        AsyncWriteExt::write_all(self, bytes)
            .await
            .map_err(|e| e.to_string())
    }

    fn resize(&self, size: PtySize) -> Result<(), String> {
        PtyWriter::resize(self, size).map_err(|e| e.to_string())
    }
}

/// Applies requests until the handle is dropped or the PTY stops accepting
/// them. Dropping `hangup` on the way out tells the reader to let go of the
/// master: it holds the other half, so without that the master would stay open
/// and the child would never see a hang-up.
async fn write_task<W: PaneWriter>(
    mut writer: W,
    mut requests: mpsc::Receiver<PaneRequest>,
    mut handle_dropped: oneshot::Receiver<()>,
    hangup: oneshot::Sender<()>,
) {
    let _hangup = hangup;
    loop {
        // Dropping the handle abandons queued requests and an in-flight write
        // alike: the pane is going away, so nobody wants them delivered.
        let request = tokio::select! {
            biased;
            _ = &mut handle_dropped => break,
            request = requests.recv() => request,
        };
        let Some(request) = request else { break };
        let apply = async {
            match request {
                PaneRequest::Write(bytes) => writer.write_all(&bytes).await,
                PaneRequest::Resize(size) => writer.resize(pty_size(size)),
            }
        };
        let result = tokio::select! {
            biased;
            _ = &mut handle_dropped => break,
            result = apply => result,
        };
        if let Err(err) = result {
            tracing::warn!(%err, "pane request failed; closing the pane's input");
            break;
        }
    }
}

/// What the read task needs from a pane's output side. A trait only so tests
/// can supply output that never runs dry; production has one implementation.
trait PaneReader: Send {
    /// Reads some output into `buf`, returning how much; 0 means EOF.
    fn read(&mut self, buf: &mut [u8]) -> impl Future<Output = std::io::Result<usize>> + Send;
}

impl PaneReader for PtyReader {
    async fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        AsyncReadExt::read(self, buf).await
    }
}

/// Forwards output until EOF or hang-up, then reports the exit.
///
/// Sending to `events` waits when the state inbox is full. That backpressure
/// is intentional and bounded by the inbox: a flooding child stalls its own
/// pane, not the server. A stalled send is not interrupted by the handle being
/// dropped; the pane ends once the inbox drains.
async fn read_task<R: PaneReader>(
    pane: PaneId,
    mut reader: R,
    mut child: Child,
    events: mpsc::Sender<PaneEvent>,
    mut hangup: oneshot::Receiver<()>,
) {
    let mut buf = vec![0; MAX_CHUNK];
    let mut drain_until = None;
    let mut cancelled = false;
    loop {
        let read = tokio::select! {
            read = async {
                match drain_until {
                    // `timeout_at` polls the read first, so a descendant that
                    // never stops writing would otherwise outrun the deadline.
                    Some(deadline) if Instant::now() >= deadline => Ok(0),
                    Some(deadline) => timeout_at(deadline, reader.read(&mut buf))
                        .await
                        .unwrap_or(Ok(0)),
                    None => reader.read(&mut buf).await,
                }
            } => read,
            // Only ever resolves with `Err`: the sender is dropped, never used.
            _ = &mut hangup => {
                cancelled = true;
                break;
            }
            // The slave can stay open after the process exits (a background
            // job holds it), so EOF alone cannot be relied on to end the pane.
            _ = child.wait(), if drain_until.is_none() => {
                drain_until = Some(Instant::now() + EXIT_DRAIN);
                continue;
            }
        };
        match read {
            Ok(0) => break,
            Ok(n) => {
                let output = PaneEvent::Output {
                    pane,
                    bytes: buf[..n].to_vec(),
                };
                if events.send(output).await.is_err() {
                    cancelled = true;
                    break;
                }
            }
            Err(err) => {
                tracing::warn!(%pane, %err, "reading from the pane failed");
                break;
            }
        }
    }
    // Release the master before waiting, so a child that is still running is
    // hung up on rather than waited for forever.
    drop(reader);
    if let Err(err) = reap(&mut child, cancelled).await {
        tracing::warn!(%pane, %err, "waiting for the pane's process failed");
    }
    // The receiver being gone means the server is shutting down.
    let _ = events.send(PaneEvent::Exited { pane }).await;
}

/// Waits for the pane's process. When the pane was cancelled nobody wants its
/// output, so a process that outlasts the hang-up and [`TEARDOWN_GRACE`] (one
/// that ignores `SIGHUP`) is killed rather than waited for forever.
async fn reap(child: &mut Child, cancelled: bool) -> std::io::Result<ExitStatus> {
    if !cancelled {
        return child.wait().await;
    }
    if let Ok(status) = timeout(TEARDOWN_GRACE, child.wait()).await {
        return status;
    }
    child.start_kill()?;
    child.wait().await
}

#[cfg(test)]
mod tests;
