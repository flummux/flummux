//! Pane processes on PTYs, with one reader and one writer task per pane.

use std::ffi::OsString;
use std::path::PathBuf;

use flummux_protocol::Size;
use flummux_pty::{PtyCommand, PtyReader, PtySize, PtyWriter};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Child;
use tokio::sync::{mpsc, oneshot};

use crate::model::PaneId;

/// The largest chunk of output sent in one [`PaneEvent::Output`].
const MAX_CHUNK: usize = 64 * 1024;
/// How many requests may queue for a pane before senders wait.
const REQUEST_QUEUE: usize = 256;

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

/// The way to talk to a running pane. Dropping it ends the pane: the master
/// closes, which hangs up the child, so teardown needs no explicit kill.
#[derive(Debug)]
pub(crate) struct PaneHandle {
    /// Requests for the pane's writer task. Use `try_send` only (see
    /// [`PaneRequest`]).
    pub(crate) tx: mpsc::Sender<PaneRequest>,
    /// Dropped with the handle. The writer watches it separately from the
    /// queue, because it may be stuck writing to a child that is not reading
    /// and so never get to see the queue close.
    _alive: oneshot::Sender<()>,
}

impl PaneHandle {
    /// A handle that sends requests on `tx`. Also returns the receiver that
    /// resolves (with an error) when the handle drops, for the writer task.
    pub(crate) fn new(tx: mpsc::Sender<PaneRequest>) -> (PaneHandle, oneshot::Receiver<()>) {
        let (alive_tx, alive_rx) = oneshot::channel();
        (
            PaneHandle {
                tx,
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
        if spec.argv.is_empty() {
            return Err(SpawnError::EmptyCommand);
        }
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
        let (reader, writer) = pty.split();
        let (tx, rx) = mpsc::channel(REQUEST_QUEUE);
        let (hangup_tx, hangup_rx) = oneshot::channel();
        let (handle, alive_rx) = PaneHandle::new(tx);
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

/// Applies requests until the handle is dropped or the PTY stops accepting
/// them. Dropping `hangup` on the way out tells the reader to let go of the
/// master: it holds the other half, so without that the master would stay open
/// and the child would never see a hang-up.
async fn write_task(
    mut writer: PtyWriter,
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
                PaneRequest::Write(bytes) => {
                    writer.write_all(&bytes).await.map_err(|e| e.to_string())
                }
                PaneRequest::Resize(size) => {
                    writer.resize(pty_size(size)).map_err(|e| e.to_string())
                }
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

/// Forwards output until EOF or hang-up, then reports the exit.
///
/// Sending to `events` waits when the state inbox is full. That backpressure
/// is intentional and bounded by the inbox: a flooding child stalls its own
/// pane, not the server. A stalled send is not interrupted by the handle being
/// dropped; the pane ends once the inbox drains.
async fn read_task(
    pane: PaneId,
    mut reader: PtyReader,
    mut child: Child,
    events: mpsc::Sender<PaneEvent>,
    mut hangup: oneshot::Receiver<()>,
) {
    let mut buf = vec![0; MAX_CHUNK];
    loop {
        let read = tokio::select! {
            read = reader.read(&mut buf) => read,
            // Only ever resolves with `Err`: the sender is dropped, never used.
            _ = &mut hangup => break,
        };
        match read {
            Ok(0) => break,
            Ok(n) => {
                let output = PaneEvent::Output {
                    pane,
                    bytes: buf[..n].to_vec(),
                };
                if events.send(output).await.is_err() {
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
    if let Err(err) = child.wait().await {
        tracing::warn!(%pane, %err, "waiting for the pane's process failed");
    }
    // The receiver being gone means the server is shutting down.
    let _ = events.send(PaneEvent::Exited { pane }).await;
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::time::timeout;

    use super::*;

    /// Only a guard against hangs: every wait below ends on a condition.
    const GUARD: Duration = Duration::from_secs(10);
    const PANE: PaneId = PaneId(3);
    const SIZE: Size = Size { cols: 80, rows: 24 };

    fn spec(argv: &[&str]) -> SpawnSpec {
        SpawnSpec {
            argv: argv.iter().map(|a| (*a).to_owned()).collect(),
            cwd: None,
            env: Vec::new(),
        }
    }

    fn sh(script: &str) -> SpawnSpec {
        spec(&["/bin/sh", "-c", script])
    }

    fn start(spec: SpawnSpec) -> (PaneHandle, mpsc::Receiver<PaneEvent>) {
        let (events, rx) = mpsc::channel(64);
        let handle = PtySpawner::new(events)
            .spawn(PANE, spec, SIZE)
            .expect("spawn succeeds");
        (handle, rx)
    }

    async fn next(rx: &mut mpsc::Receiver<PaneEvent>) -> Option<PaneEvent> {
        timeout(GUARD, rx.recv()).await.expect("event arrives")
    }

    /// Collects output until `Exited` (which must be the last event) or, if
    /// given, until the output contains `needle`.
    async fn collect(rx: &mut mpsc::Receiver<PaneEvent>, needle: Option<&str>) -> String {
        let mut out = String::new();
        while needle.is_none_or(|n| !out.contains(n)) {
            match next(rx).await.expect("channel open until Exited") {
                PaneEvent::Output { pane, bytes } => {
                    assert_eq!(pane, PANE);
                    assert!(bytes.len() <= MAX_CHUNK);
                    out.push_str(&String::from_utf8_lossy(&bytes));
                }
                PaneEvent::Exited { pane } => {
                    assert_eq!(pane, PANE);
                    return out;
                }
            }
        }
        out
    }

    async fn collect_until_exit(rx: &mut mpsc::Receiver<PaneEvent>) -> String {
        collect(rx, None).await
    }

    #[tokio::test]
    async fn output_then_exactly_one_exit() {
        let (handle, mut rx) = start(sh("printf hi"));
        assert!(collect_until_exit(&mut rx).await.contains("hi"));
        // The tasks end after `Exited`, so the channel closes with nothing
        // further, unless the handle's sender is what keeps it open.
        drop(handle);
        assert_eq!(next(&mut rx).await, None);
    }

    #[tokio::test]
    async fn requests_reach_the_pty() {
        let (handle, mut rx) = start(sh("stty size; read _; stty size"));
        // Resizing before the first `stty` has run would race it.
        collect(&mut rx, Some("24 80")).await;
        let resize = PaneRequest::Resize(Size::new(100, 30));
        handle.tx.send(resize).await.expect("pane is listening");
        let newline = PaneRequest::Write(b"\n".to_vec());
        handle.tx.send(newline).await.expect("pane is listening");
        assert!(collect_until_exit(&mut rx).await.contains("30 100"));
    }

    #[tokio::test]
    async fn dropping_handle_ends_the_pane() {
        let (handle, mut rx) = start(spec(&["/bin/cat"]));
        drop(handle);
        collect_until_exit(&mut rx).await;
    }

    #[tokio::test]
    async fn dropping_handle_ends_a_pane_blocked_in_a_write() {
        // `sleep` never reads. Raw mode makes the line discipline queue input
        // instead of discarding the overflow, so the writer blocks once it is
        // full. Output is awaited first so the flood cannot beat `stty`.
        let (handle, mut rx) = start(sh("stty raw -echo; printf R; sleep 60"));
        collect(&mut rx, Some("R")).await;
        let flood = PaneRequest::Write(vec![b'x'; 1024 * 1024]);
        handle.tx.send(flood).await.expect("pane is listening");
        drop(handle);
        collect_until_exit(&mut rx).await;
    }

    #[tokio::test]
    async fn env_and_cwd_are_applied() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut pane = sh(r#"printf "%s %s" "$FLUMMUX_PANE" "$PWD""#);
        pane.cwd = Some(dir.path().to_owned());
        pane.env = vec![("FLUMMUX_PANE".to_owned(), "%3".to_owned())];
        let (_handle, mut rx) = start(pane);
        let out = collect_until_exit(&mut rx).await;
        let dir = dir.path().canonicalize().expect("canonical path");
        assert!(out.contains("%3 "), "{out}");
        assert!(out.contains(dir.to_str().expect("utf-8 path")), "{out}");
    }

    #[test]
    fn empty_argv_is_rejected() {
        let (events, _rx) = mpsc::channel(1);
        let result = PtySpawner::new(events).spawn(PANE, spec(&[]), SIZE);
        assert!(matches!(result, Err(SpawnError::EmptyCommand)));
    }

    #[tokio::test]
    async fn missing_binary_is_an_error_not_a_panic() {
        let (events, mut rx) = mpsc::channel(8);
        let result = PtySpawner::new(events).spawn(PANE, spec(&["/nonexistent"]), SIZE);
        if let Ok(_handle) = result {
            collect_until_exit(&mut rx).await;
        }
    }
}
