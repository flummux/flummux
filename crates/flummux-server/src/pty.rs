//! Pane processes on PTYs, with one reader and one writer task per pane.

use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::time::Duration;

use flummux_protocol::{ClientEnvironment, Size};
use flummux_pty::{
    ForegroundProbe, PtyCommand, PtyReader, PtySize, PtyWriter, process_group_exists,
};
use rustix::process::{Signal, kill_process, kill_process_group};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Child;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{Instant, timeout, timeout_at};

use crate::job::leader_of;
use crate::model::{PaneExit, PaneId};
use crate::start_dir::{self, StartDir};

pub(crate) mod input;

use input::{Backlog, Drain};

/// The largest chunk of output sent in one [`PaneEvent::Output`].
const MAX_CHUNK: usize = 64 * 1024;
/// How many bytes of typed input may queue for a pane before it is busy: the
/// largest message, so that any one `Input` a client can send fits an empty
/// backlog. It is far beyond any paste a person makes. With
/// [`REPLY_BACKLOG`], it bounds what one pane's program can keep queued by
/// not reading its input: at most `INPUT_BACKLOG + REPLY_BACKLOG` bytes,
/// plus the one write being written, which has left the queue.
pub(crate) const INPUT_BACKLOG: usize = 16 * 1024 * 1024;
/// How many bytes of terminal replies (answers to the program's queries,
/// such as cursor position reports) may queue for a pane besides its typed
/// input. Every reply is a few dozen bytes at most, and a well-behaved
/// program asks a handful of questions and reads the answers, so only one
/// that keeps asking without reading its input, thousands of replies deep,
/// reaches it. Replies past it are dropped.
pub(crate) const REPLY_BACKLOG: usize = 64 * 1024;
/// How long to keep collecting output after the pane's process has exited, for
/// a descendant that still holds the slave open. Time spent waiting for room
/// in the state inbox or for a read to be fed does not count, so this is not a
/// wall-clock bound: a descendant that never stops writing keeps the pane open
/// for this long plus however long each of its reads takes to send and feed.
const EXIT_DRAIN: Duration = Duration::from_millis(250);
/// How long a pane's process gets to react to the hang-up once its handle is
/// dropped or a write to its terminal fails, before its process group is
/// killed.
pub(crate) const TEARDOWN_GRACE: Duration = Duration::from_secs(1);

/// What to run in a pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SpawnSpec {
    /// The program followed by its arguments. Must not be empty.
    pub(crate) argv: Vec<String>,
    /// The name the program sees as its argv[0] when not `argv[0]` (`-zsh`
    /// for a login shell).
    pub(crate) arg0: Option<String>,
    /// Where it starts.
    pub(crate) cwd: StartDir,
    /// The home directory, where it starts when the directory remembered
    /// for it cannot be used.
    pub(crate) home: Option<PathBuf>,
    /// Variables added to the inherited environment.
    pub(crate) env: Vec<(String, String)>,
    /// The variables that the pane's session took from a client: those the
    /// client has are set, and the others are left out of the inherited
    /// environment. `None` leaves the inherited ones as they are.
    pub(crate) environment: Option<ClientEnvironment>,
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

/// Names the process in a pane's foreground and its process group, the
/// directory the pane is in, and the process the pane started. A trait so state
/// tests can say what a pane is running.
pub(crate) trait ProcessProbe: Send + fmt::Debug {
    /// The name of the foreground process group's leader or, when it cannot be
    /// read, of the session's leader, the process the pane started. `None` when
    /// neither can be read.
    ///
    /// Runs on the state task, so it must not wait. [`ForegroundProbe`] makes
    /// a `TIOCGPGRP` ioctl and, for the session's leader, a `TIOCGSID` one, and
    /// reads each name from procfs (Linux) or `proc_name(3)` (macOS), none of
    /// which waits on I/O.
    fn command(&self) -> Option<String>;

    /// The working directory of the foreground process group's leader or, when
    /// it cannot be read, of the session's leader, the process the pane
    /// started. `None` when neither can be read.
    ///
    /// Runs on the state task. [`ForegroundProbe`] makes a `TIOCGPGRP` ioctl
    /// and, for the session's leader, a `TIOCGSID` one, and on Linux reads a
    /// procfs link for each, none of which waits on I/O. On macOS the kernel
    /// asks the directory's file system for its attributes, which can wait
    /// while a network mount does not answer, as in tmux. So it is asked for
    /// only when a format may show it
    /// ([`PaneFields::current_path`](crate::command::PaneFields::current_path)).
    fn directory(&self) -> Option<String>;

    /// The id of the foreground process group, or `None` when it cannot be
    /// read.
    ///
    /// Runs on the state task, so it must not wait. [`ForegroundProbe`] makes
    /// one `TIOCGPGRP` ioctl, which does not wait.
    fn group(&self) -> Option<u32>;

    /// Whether the process group `group` still has a process in it, whether
    /// or not it holds the foreground.
    ///
    /// Runs on the state task, so it must not wait. [`process_group_exists`]
    /// makes one `kill` system call that sends no signal, which does not
    /// wait.
    fn group_exists(&self, group: u32) -> bool;

    /// The id of the process the pane started, or `None` when it is not
    /// known.
    fn pid(&self) -> Option<u32>;
}

/// What a pane started on a real PTY reports about its processes.
#[derive(Debug)]
struct PaneProcess {
    /// Reads the PTY's foreground process.
    foreground: ForegroundProbe,
    /// The id of the child the spawner started, taken before anything could
    /// reap it.
    pid: Option<u32>,
}

impl ProcessProbe for PaneProcess {
    fn command(&self) -> Option<String> {
        self.foreground.command()
    }

    fn directory(&self) -> Option<String> {
        self.foreground.directory()
    }

    fn group(&self) -> Option<u32> {
        self.foreground.group()
    }

    fn group_exists(&self, group: u32) -> bool {
        process_group_exists(group)
    }

    fn pid(&self) -> Option<u32> {
        self.pid
    }
}

/// The way to talk to a running pane. Dropping it ends the pane: the master
/// closes, which hangs up the child, and a child that ignores the hang-up has
/// its process group killed after [`TEARDOWN_GRACE`]. A pane whose process has
/// not started yet is ended as soon as it starts.
#[derive(Debug)]
pub(crate) struct PaneHandle {
    /// Bytes for the pane's writer task to type into the pane, in order:
    /// typed input, and the terminal's replies to the program's queries.
    ///
    /// [`Backlog::write`] and [`Backlog::reply`] never wait, and the state
    /// loop must never wait on a pane some other way. The reader task can be
    /// blocked on the state inbox while the loop is busy, and the writer on a
    /// child that is not reading; a loop waiting for room here could close
    /// that cycle and stall the whole server. So typed input that would take
    /// the typed input queued past [`INPUT_BACKLOG`] is refused whole, as are
    /// replies that would take the replies queued past their own bound,
    /// [`REPLY_BACKLOG`], and any write once the writer is gone.
    pub(crate) input: Backlog,
    /// The pane's terminal size, for the writer task to apply to the PTY.
    /// Only the newest size counts: one sent before the writer applies the
    /// previous replaces it. `send` never waits, and it fails only once the
    /// writer is gone.
    pub(crate) size: watch::Sender<Size>,
    /// Names the process the pane is running. `None` until the pane's process
    /// has started.
    pub(crate) probe: Option<Box<dyn ProcessProbe>>,
    /// Dropped with the handle. The writer watches it separately from the
    /// queue, because it may be stuck writing to a child that is not reading
    /// and so never get to see the queue close.
    _alive: oneshot::Sender<()>,
}

impl PaneHandle {
    /// A handle for a pane whose process has not started, at `size`, with an
    /// input backlog that holds `backlog` bytes of typed input. Also returns
    /// the far ends of its channels, which the spawner takes to start the
    /// process.
    pub(crate) fn starting(size: Size, backlog: usize) -> (PaneHandle, PaneIo) {
        let (input_tx, input_rx) = input::channel(backlog);
        let (size_tx, size_rx) = watch::channel(size);
        let (alive_tx, alive_rx) = oneshot::channel();
        (
            PaneHandle {
                input: input_tx,
                size: size_tx,
                probe: None,
                _alive: alive_tx,
            },
            PaneIo {
                input: input_rx,
                sizes: size_rx,
                alive: alive_rx,
            },
        )
    }

    /// A handle with no process behind it, for a pane at `size` whose process
    /// is let go: what is typed into it is refused and its sizes go nowhere.
    pub(crate) fn unconnected(size: Size) -> PaneHandle {
        PaneHandle::starting(size, 0).0
    }
}

/// The ends of a pane's channels that its process is started with: the
/// handle's far ends.
#[derive(Debug)]
pub(crate) struct PaneIo {
    /// The writes to type into the pane, in order.
    pub(crate) input: Drain,
    /// The pane's terminal size; only the newest counts.
    pub(crate) sizes: watch::Receiver<Size>,
    /// Resolves, with an error, when the pane's handle drops.
    pub(crate) alive: oneshot::Receiver<()>,
}

/// What a spawner needs to start one pane's process.
#[derive(Debug)]
pub(crate) struct PaneStart {
    /// The pane the process is for.
    pub(crate) pane: PaneId,
    /// What to run.
    pub(crate) spec: SpawnSpec,
    /// The pane's channels.
    pub(crate) io: PaneIo,
}

impl PaneStart {
    /// Checks the spec and takes the start apart, with the newest size the
    /// pane has, which counts as seen.
    ///
    /// # Errors
    ///
    /// [`SpawnError::EmptyCommand`] when the spec's `argv` is empty.
    pub(crate) fn open(self) -> Result<(PaneId, SpawnSpec, Size, PaneIo), SpawnError> {
        let Self { pane, spec, mut io } = self;
        spec.check()?;
        let size = *io.sizes.borrow_and_update();
        Ok((pane, spec, size, io))
    }
}

/// Held with a read until all of it is fed. Dropping it lets the pane's
/// reader read again. The receiver resolves, with an error, when it is
/// dropped.
#[derive(Debug)]
pub(crate) struct NextRead {
    /// Never sent on: only its drop matters.
    _unfed: oneshot::Sender<()>,
}

impl NextRead {
    /// A new `NextRead`, and the receiver the pane's reader waits on.
    pub(crate) fn new() -> (NextRead, oneshot::Receiver<()>) {
        let (tx, rx) = oneshot::channel();
        (NextRead { _unfed: tx }, rx)
    }
}

/// Something a pane reports back.
#[derive(Debug)]
pub(crate) enum PaneEvent {
    /// The pane printed these bytes.
    Output {
        /// The pane that printed.
        pane: PaneId,
        /// At most 64 KiB of output.
        bytes: Vec<u8>,
        /// Dropped once all of `bytes` is fed. Until then the pane's reader
        /// reads nothing more.
        next: NextRead,
    },
    /// The pane's process is gone. Sent exactly once, after all output and,
    /// unless the pane's handle was dropped or a write to the pane failed
    /// first, once the last output is fed.
    Exited {
        /// The pane that ended.
        pane: PaneId,
        /// How its process ended.
        exit: PaneExit,
    },
}

/// Why a pane could not be started.
#[derive(Debug, thiserror::Error)]
pub enum SpawnError {
    /// The command's `argv` was empty.
    #[error("the command to run is empty")]
    EmptyCommand,
    /// The directory the process was to start in cannot be used.
    #[error("cannot use the directory {}", start_dir::quoted(.dir))]
    Directory {
        /// The directory.
        dir: PathBuf,
        /// Why not.
        source: std::io::Error,
    },
    /// The PTY could not be set up or the program could not start.
    #[error("cannot start the pane's process")]
    Pty(#[source] flummux_pty::PtyError),
    /// The blocking task that was starting the process panicked or was
    /// cancelled.
    #[error("the pane's start was cut short")]
    Interrupted(#[source] tokio::task::JoinError),
    /// The pane was closed before its process was started, so nothing was
    /// run.
    #[error("the pane closed before its process started")]
    Closed,
}

/// Starts pane processes. A trait so state tests can run without real PTYs.
pub(crate) trait PaneSpawner: Send + Sync {
    /// Starts `start.spec` at the newest size in `start.io.sizes`, marking it
    /// seen. A start whose pane's handle is dropped before the process is
    /// started, also while its directory is being resolved, runs nothing. On
    /// success the spawner owns `start.io`: it types the input, applies
    /// later sizes, and ends the process once the pane's handle is dropped,
    /// even if that happened while the process was starting.
    ///
    /// May block (a `stat` of the directory, fork, `chdir`, `exec`): it runs
    /// on a blocking thread, never on the state task.
    ///
    /// # Errors
    ///
    /// [`SpawnError`] if the command is empty or cannot be started, the
    /// directory named for it cannot be used, or the pane's handle was
    /// dropped first.
    fn spawn(&self, start: PaneStart) -> Result<Box<dyn ProcessProbe>, SpawnError>;
}

/// Spawns panes on real PTYs and reports their output on one channel.
#[derive(Debug)]
pub(crate) struct PtySpawner {
    events: mpsc::Sender<PaneEvent>,
    /// Never sent on. Each pane's read task holds a clone until it ends, once
    /// its process is reaped or reaping it has failed and been logged, so the
    /// receiver sees the channel close once this spawner and every pane it
    /// started are gone.
    teardowns: mpsc::Sender<()>,
}

impl PtySpawner {
    /// A spawner whose panes send their events to `events`. The receiver of
    /// `teardowns` sees that channel close once this spawner is dropped and
    /// every pane it started has been torn down.
    pub(crate) fn new(events: mpsc::Sender<PaneEvent>, teardowns: mpsc::Sender<()>) -> Self {
        Self { events, teardowns }
    }
}

fn pty_size(size: Size) -> PtySize {
    PtySize {
        cols: size.cols,
        rows: size.rows,
    }
}

/// Fails once the pane's handle, which holds the other end of `alive`, is
/// dropped.
fn check_open(alive: &mut oneshot::Receiver<()>) -> Result<(), SpawnError> {
    match alive.try_recv() {
        Err(oneshot::error::TryRecvError::Closed) => Err(SpawnError::Closed),
        _ => Ok(()),
    }
}

/// The directory `resolve` finds for a pane that is open both before and
/// after: on a slow mount `resolve` can block for long enough that the pane
/// is closed meanwhile.
///
/// # Errors
///
/// [`SpawnError::Closed`] when the pane's handle was dropped, or the error
/// of `resolve`.
fn resolve_while_open(
    alive: &mut oneshot::Receiver<()>,
    resolve: impl FnOnce() -> Result<PathBuf, SpawnError>,
) -> Result<PathBuf, SpawnError> {
    check_open(alive)?;
    let dir = resolve()?;
    check_open(alive)?;
    Ok(dir)
}

/// Why a start in `dir` failed: the directory, when it cannot be used any
/// more, since `error` then cannot tell it from a missing program.
fn start_error(error: flummux_pty::PtyError, dir: &Path) -> SpawnError {
    match start_dir::check(dir) {
        Err(unusable) => unusable,
        Ok(()) => SpawnError::Pty(error),
    }
}

/// The command that runs `spec` in `dir`.
fn pty_command(spec: SpawnSpec, dir: PathBuf) -> PtyCommand {
    let mut env: Vec<(OsString, OsString)> = spec
        .env
        .into_iter()
        .map(|(name, value)| (name.into(), value.into()))
        .collect();
    let mut unset = Vec::new();
    for (name, value) in spec.environment.iter().flat_map(ClientEnvironment::vars) {
        match value {
            Some(value) => env.push((name.into(), value.to_owned())),
            None => unset.push(name.into()),
        }
    }
    PtyCommand {
        argv: spec.argv.into_iter().map(OsString::from).collect(),
        arg0: spec.arg0.map(OsString::from),
        cwd: Some(dir),
        env,
        unset,
        clear_env: false,
    }
}

impl PaneSpawner for PtySpawner {
    fn spawn(&self, start: PaneStart) -> Result<Box<dyn ProcessProbe>, SpawnError> {
        let (pane, spec, size, mut io) = start.open()?;
        let dir = resolve_while_open(&mut io.alive, || spec.cwd.resolve(spec.home.as_deref()))?;
        let command = pty_command(spec, dir.clone());
        let (pty, child) = flummux_pty::spawn(&command, pty_size(size))
            .map_err(|error| start_error(error, &dir))?;
        let probe = Box::new(PaneProcess {
            foreground: pty.foreground(),
            pid: child.id(),
        });
        let reading = start_tasks(pane, pty.split(), child, io, self.events.clone());
        let teardown = self.teardowns.clone();
        tokio::spawn(async move {
            reading.await;
            drop(teardown);
        });
        Ok(probe)
    }
}

/// Starts the write task of `pane`, whose process `child` runs on the PTY
/// with these two halves, and returns its read task for the caller to run.
fn start_tasks<R: PaneReader, W: PaneWriter + 'static>(
    pane: PaneId,
    (reader, writer): (R, W),
    child: Child,
    io: PaneIo,
    events: mpsc::Sender<PaneEvent>,
) -> impl Future<Output = ()> + Send {
    let (hangup_tx, hangup_rx) = oneshot::channel();
    let (read_failed_tx, read_failed_rx) = oneshot::channel();
    tokio::spawn(write_task(writer, io, read_failed_rx, hangup_tx));
    read_task(pane, reader, child, events, hangup_rx, read_failed_tx)
}

/// What the write task needs from a pane's input side. A trait only so tests
/// can stall a write at a known point; production has one implementation.
trait PaneWriter: Send {
    /// Makes one write of a prefix of `bytes`, waiting while the child is not
    /// reading, and returns how many bytes it took.
    ///
    /// Cancel safe: dropped before it completes, it has written nothing.
    fn write(&mut self, bytes: &[u8]) -> impl Future<Output = Result<usize, String>> + Send;
    /// Changes the terminal size.
    fn resize(&self, size: PtySize) -> Result<(), String>;
}

impl PaneWriter for PtyWriter {
    async fn write(&mut self, bytes: &[u8]) -> Result<usize, String> {
        AsyncWriteExt::write(self, bytes)
            .await
            .map_err(|e| e.to_string())
    }

    fn resize(&self, size: PtySize) -> Result<(), String> {
        PtyWriter::resize(self, size).map_err(|e| e.to_string())
    }
}

/// Types into the pane and applies its sizes (see [`type_queued`]), until the
/// handle is dropped, a write fails or the read task reports a failed read.
///
/// This task and the read task each hold the master, and the kernel hangs up
/// the child once both let go. Whatever ends the typing, this task lets go of
/// the writer at once. A failed write is reported with [`InputFailed`], and a
/// dropped handle by dropping `hangup`, and either makes the reader let go
/// too. After a failed read the reader already has, and this task stays until
/// the handle is dropped, for two reasons: only then may it drop `hangup`, and
/// the state takes a pane whose sizes nobody receives for one that is gone, so
/// a pane whose process runs on would no longer be fitted to its layout.
async fn write_task<W: PaneWriter>(
    writer: W,
    io: PaneIo,
    read_failed: oneshot::Receiver<OutputFailed>,
    hangup: oneshot::Sender<InputFailed>,
) {
    let PaneIo {
        input,
        mut sizes,
        alive: mut handle_dropped,
    } = io;
    tokio::select! {
        biased;
        Ok(OutputFailed) = read_failed => {}
        // Dropping the handle abandons queued input and an in-flight write
        // alike: the pane is going away, so nobody wants them delivered.
        _ = &mut handle_dropped => return,
        typed = type_queued(writer, input, &mut sizes) => {
            if let Err(err) = typed {
                tracing::warn!(%err, "writing to the pane failed; hanging up its process");
                let _ = hangup.send(InputFailed);
            }
            return;
        }
    }
    let _ = handle_dropped.await;
}

/// Types `input` into the pane and applies the newest of `sizes`, until the
/// input ends. A size is applied before the next write starts and
/// while a write waits on the child, so input the child is not reading never
/// holds it back. A size the PTY refuses is logged and the pane keeps its old
/// size.
///
/// # Errors
///
/// Why a write failed, which ends the typing.
async fn type_queued<W: PaneWriter>(
    mut writer: W,
    mut input: Drain,
    sizes: &mut watch::Receiver<Size>,
) -> Result<(), String> {
    loop {
        tokio::select! {
            biased;
            Ok(()) = sizes.changed() => apply_size(&writer, sizes),
            bytes = input.recv() => {
                let Some(bytes) = bytes else { return Ok(()) };
                write_through(&mut writer, &bytes, sizes).await?;
            }
        }
    }
}

/// Sent by the write task to the read task when it ends because a write
/// failed.
#[derive(Debug)]
struct InputFailed;

/// Sent by the read task to the write task when a read failed.
#[derive(Debug)]
struct OutputFailed;

/// Applies the newest size in `sizes` to the PTY, marking it seen. A size
/// the PTY refuses is logged and the pane keeps its old size: a pane whose
/// PTY is really gone ends on its next write or at its reader's EOF.
fn apply_size<W: PaneWriter>(writer: &W, sizes: &mut watch::Receiver<Size>) {
    let size = *sizes.borrow_and_update();
    if let Err(err) = writer.resize(pty_size(size)) {
        tracing::warn!(%err, ?size, "resizing the pane failed; it keeps its old size");
    }
}

/// Writes all of `bytes`, applying any size that arrives while the child is
/// not reading. Only one cancel-safe [`PaneWriter::write`] is in flight at a
/// time, so whatever a cancelled write took is never written twice.
async fn write_through<W: PaneWriter>(
    writer: &mut W,
    bytes: &[u8],
    sizes: &mut watch::Receiver<Size>,
) -> Result<(), String> {
    let mut offset = 0;
    while offset < bytes.len() {
        tokio::select! {
            biased;
            Ok(()) = sizes.changed() => apply_size(writer, sizes),
            written = writer.write(&bytes[offset..]) => match written? {
                0 => return Err("the pane accepted no input".to_owned()),
                n => offset += n,
            },
        }
    }
    Ok(())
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

/// Forwards output until EOF, a failed read or the hang-up, then reports the
/// exit. After a failed read, which it reports with [`OutputFailed`], or once
/// the write task reports a failed write, it hangs up the process group itself
/// and the master closes; EOF alone does neither.
///
/// One read is in flight at a time: after sending an
/// [`Output`](PaneEvent::Output), the task reads again only once its
/// [`NextRead`] is dropped, when all of it is fed. Until then the kernel's
/// PTY buffer fills and holds the program back, so the server never holds
/// more than one read of a pane's output. Time spent in that wait, and in
/// waiting for room in the state inbox to send the read, does not count
/// against [`EXIT_DRAIN`], so output a program leaves behind as it exits is
/// still read however long its last read takes to send and feed, and
/// `Exited` follows the full feeding of the last read. The drain therefore
/// bounds the time spent reading after the exit, not the time until
/// `Exited`: a descendant that never stops writing keeps the pane open for
/// as long as its reads take to send and feed. A hang-up, whether the handle
/// was dropped or a write failed, ends the wait for a read to be fed at once,
/// and all further reading: nobody wants the rest of the output of a pane that
/// is ending.
///
/// The backpressure on a flooding child is the read gate above: it reads again
/// only once its read is fed, so it stalls its own pane, not the server.
/// Sending to `events` waits only when the state inbox is full, which output
/// alone causes only when more panes than the inbox has slots have a read
/// queued at once (one `Output` per pane). A stalled send is not
/// interrupted by the handle being dropped; the pane ends once the inbox
/// drains.
async fn read_task<R: PaneReader>(
    pane: PaneId,
    mut reader: R,
    mut child: Child,
    events: mpsc::Sender<PaneEvent>,
    mut hangup: oneshot::Receiver<InputFailed>,
    read_failed: oneshot::Sender<OutputFailed>,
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
            told = &mut hangup => {
                hang_up_if_failed(&child, &told);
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
                let (next, fed) = NextRead::new();
                let output = PaneEvent::Output {
                    pane,
                    bytes: buf[..n].to_vec(),
                    next,
                };
                let waiting_since = Instant::now();
                if events.send(output).await.is_err() {
                    cancelled = true;
                    break;
                }
                tokio::select! {
                    // Only ever resolves with `Err`: the sender is dropped,
                    // never used.
                    _ = fed => {}
                    told = &mut hangup => {
                        hang_up_if_failed(&child, &told);
                        cancelled = true;
                        break;
                    }
                }
                let waited = waiting_since.elapsed();
                drain_until = drain_until.map(|at| at + waited);
            }
            Err(err) => {
                tracing::warn!(%pane, %err, "reading from the pane failed; hanging up its process");
                hang_up(&child);
                let _ = read_failed.send(OutputFailed);
                break;
            }
        }
    }
    // The reader goes before the wait. Unless the output has merely ended, the
    // writer goes too, so the master closes, which hangs up the process. The
    // wait needs that: when a session leader exits, macOS holds it back until
    // its terminal's output is read or the master is closed, even if it was
    // killed. After EOF the writer still holds the master, and dropping the
    // reader hangs up nobody.
    drop(reader);
    let pending_hangup = (!cancelled).then_some(&mut hangup);
    let reaped = reap(&mut child, pending_hangup).await;
    if let Err(err) = &reaped {
        tracing::warn!(%pane, %err, "waiting for the pane's process failed");
    }
    let exit = PaneExit::of(&reaped);
    // The receiver being gone means the server is shutting down.
    let _ = events.send(PaneEvent::Exited { pane, exit }).await;
}

/// Waits for the pane's process. Once the pane is cancelled nobody wants its
/// output, so a process that outlasts the hang-up and [`TEARDOWN_GRACE`] (one
/// that ignores `SIGHUP`) has its whole process group killed rather than being
/// waited for forever. The group is killed only in that case, while the
/// leader is still unreaped; the leader is then reaped, so its status is
/// collected.
///
/// `hangup` resolves when the pane is cancelled: its handle is dropped, or a
/// write to it fails. It is `None` when that has already happened. Output can
/// end (EOF or a read error) while the process runs on, so the pane may still
/// be cancelled during this wait. Until it is, the wait has no limit, for a
/// process hung up after a failed read as for one whose output has ended.
async fn reap(
    child: &mut Child,
    hangup: Option<&mut oneshot::Receiver<InputFailed>>,
) -> std::io::Result<ExitStatus> {
    if let Some(hangup) = hangup {
        tokio::select! {
            status = child.wait() => return status,
            told = hangup => hang_up_if_failed(child, &told),
        }
    }
    if let Ok(status) = timeout(TEARDOWN_GRACE, child.wait()).await {
        return status;
    }
    signal_group(child, Signal::KILL)?;
    child.wait().await
}

/// Hangs up the process group of the pane's process if the write task `told`
/// of a failed write. If it told nothing, the pane's handle is gone: the
/// master closes, and the kernel sends the hang-up.
fn hang_up_if_failed(child: &Child, told: &Result<InputFailed, oneshot::error::RecvError>) {
    if told.is_ok() {
        hang_up(child);
    }
}

/// Hangs up the process group of the pane's process because its terminal
/// failed. The master closes too, but the kernel then hangs up only the
/// session leader, which can see both. A hang-up that cannot be sent is logged
/// and goes no further, so the caller still waits for the process.
fn hang_up(child: &Child) {
    if let Err(err) = signal_group(child, Signal::HUP) {
        tracing::warn!(%err, "cannot hang up the pane's process");
    }
}

/// Sends `signal` to the process group of the pane's process, or to nobody
/// once that process is reaped.
///
/// The process is a session leader ([`flummux_pty::spawn`]), so its pid names
/// its group. The pid is only known while the leader is unreaped, which keeps
/// it from naming anyone else's group. Processes that moved to another group
/// are not the pane's and are left alone. If the group cannot be signalled,
/// the leader alone is.
fn signal_group(child: &Child, signal: Signal) -> std::io::Result<()> {
    let Some(leader) = leader_of(child) else {
        return Ok(());
    };
    if let Err(err) = kill_process_group(leader, signal) {
        tracing::warn!(%err, ?signal, "cannot signal the pane's process group; signalling its leader");
        kill_process(leader, signal)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "../tests/fifo/mod.rs"]
pub(crate) mod fifo;

#[cfg(test)]
mod tests {
    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::process::ExitStatusExt;
    use std::pin::{Pin, pin};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::{Context, Poll, Waker};
    use std::time::Duration;

    use tokio::sync::mpsc::error::TryRecvError;
    use tokio::task::JoinHandle;

    use super::fifo::{closed, fifo, reading_end};
    use super::*;

    mod failing;

    /// Only a guard against hangs: every wait below ends on a condition.
    const GUARD: Duration = Duration::from_secs(10);
    const PANE: PaneId = PaneId(3);
    const SIZE: Size = Size { cols: 80, rows: 24 };

    fn spec(argv: &[&str]) -> SpawnSpec {
        SpawnSpec {
            argv: argv.iter().map(|a| (*a).to_owned()).collect(),
            arg0: None,
            cwd: StartDir::Remembered(None),
            home: None,
            env: Vec::new(),
            environment: None,
        }
    }

    fn sh(script: &str) -> SpawnSpec {
        spec(&["/bin/sh", "-c", script])
    }

    /// A start for `spec`, and its pane's handle.
    fn a_start(spec: SpawnSpec) -> (PaneHandle, PaneStart) {
        let (handle, io) = PaneHandle::starting(SIZE, INPUT_BACKLOG);
        let start = PaneStart {
            pane: PANE,
            spec,
            io,
        };
        (handle, start)
    }

    fn start(spec: SpawnSpec) -> (PaneHandle, mpsc::Receiver<PaneEvent>) {
        let (mut handle, io) = PaneHandle::starting(SIZE, INPUT_BACKLOG);
        let (probe, rx) = spawn_with(spec, io);
        handle.probe = Some(probe);
        (handle, rx)
    }

    /// Starts `spec` with the pane ends `io`, returning its probe and events.
    fn spawn_with(
        spec: SpawnSpec,
        io: PaneIo,
    ) -> (Box<dyn ProcessProbe>, mpsc::Receiver<PaneEvent>) {
        let (events, rx) = mpsc::channel(64);
        let start = PaneStart {
            pane: PANE,
            spec,
            io,
        };
        let (teardowns, _) = mpsc::channel(1);
        let probe = PtySpawner::new(events, teardowns)
            .spawn(start)
            .expect("spawn succeeds");
        (probe, rx)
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
                PaneEvent::Output { pane, bytes, .. } => {
                    assert_eq!(pane, PANE);
                    assert!(bytes.len() <= MAX_CHUNK);
                    out.push_str(&String::from_utf8_lossy(&bytes));
                }
                PaneEvent::Exited { pane, .. } => {
                    assert_eq!(pane, PANE);
                    return out;
                }
            }
        }
        out
    }

    #[tokio::test]
    async fn the_specs_arg0_is_the_programs_name() {
        let spec = SpawnSpec {
            arg0: Some("fx-arg0".to_owned()),
            ..sh(r#"printf '[%s]' "$0""#)
        };
        let (_handle, mut rx) = start(spec);
        let out = collect_until_exit(&mut rx).await;
        assert!(out.contains("[fx-arg0]"), "{out}");
    }

    async fn collect_until_exit(rx: &mut mpsc::Receiver<PaneEvent>) -> String {
        collect(rx, None).await
    }

    /// Reads events until `Exited` and returns how the process ended.
    async fn exit_of(rx: &mut mpsc::Receiver<PaneEvent>) -> PaneExit {
        loop {
            match next(rx).await.expect("channel open until Exited") {
                PaneEvent::Output { .. } => {}
                PaneEvent::Exited { pane, exit } => {
                    assert_eq!(pane, PANE);
                    return exit;
                }
            }
        }
    }

    #[tokio::test]
    async fn the_exit_status_is_reported() {
        let (_handle, mut rx) = start(sh("exit 3"));
        assert_eq!(exit_of(&mut rx).await, PaneExit::Status(3));
    }

    #[tokio::test]
    async fn a_signal_is_reported() {
        let (_handle, mut rx) = start(sh("kill -9 $$"));
        assert_eq!(exit_of(&mut rx).await, PaneExit::Signal(9));
    }

    #[tokio::test]
    async fn output_then_exactly_one_exit() {
        let (handle, mut rx) = start(sh("printf hi"));
        assert!(collect_until_exit(&mut rx).await.contains("hi"));
        // The tasks end after `Exited`, so the channel closes with nothing
        // further, unless the handle's sender is what keeps it open.
        drop(handle);
        assert!(next(&mut rx).await.is_none());
    }

    #[tokio::test]
    async fn requests_reach_the_pty() {
        let (handle, mut rx) = start(sh("stty size; read _; stty size"));
        // Resizing before the first `stty` has run would race it.
        collect(&mut rx, Some("24 80")).await;
        let resize = handle.size.send(Size::new(100, 30));
        resize.expect("pane is listening");
        let newline = handle.input.write(b"\n".to_vec());
        newline.expect("pane is listening");
        assert!(collect_until_exit(&mut rx).await.contains("30 100"));
    }

    #[tokio::test]
    async fn a_size_sent_before_the_process_starts_is_the_size_it_starts_at() {
        let (handle, io) = PaneHandle::starting(SIZE, INPUT_BACKLOG);
        let sent = handle.size.send(Size::new(100, 30));
        sent.expect("the ends are alive");
        let (_probe, mut rx) = spawn_with(sh("stty size"), io);
        assert!(collect_until_exit(&mut rx).await.contains("30 100"));
    }

    #[tokio::test]
    async fn dropping_handle_ends_the_pane() {
        let (handle, mut rx) = start(spec(&["/bin/cat"]));
        drop(handle);
        collect_until_exit(&mut rx).await;
    }

    #[tokio::test]
    async fn the_probe_names_the_process_it_started() {
        let (handle, mut rx) = start(sh("echo $$; exec cat"));
        let out = collect(&mut rx, Some("\n")).await;
        let first = out.lines().next().expect("a line of output");
        let pid: u32 = first.trim().parse().expect("the shell's pid");
        assert_eq!(handle.probe.as_ref().unwrap().pid(), Some(pid));
        drop(handle);
        collect_until_exit(&mut rx).await;
    }

    #[tokio::test]
    async fn the_probe_gives_a_directory_with_an_odd_name() {
        let parent = tempfile::tempdir().expect("a temporary directory");
        let parent = parent.path().canonicalize().expect("it exists");
        let odd = parent.join("o #[fg=red]\n ");
        std::fs::create_dir(&odd).expect("the name is allowed");
        let (handle, mut rx) = start(SpawnSpec {
            cwd: StartDir::Named(odd.clone()),
            ..spec(&["/bin/cat"])
        });
        let probe = handle.probe.as_ref().unwrap();
        let path = odd.to_str().expect("UTF-8");
        assert_eq!(probe.directory().as_deref(), Some(path));
        std::fs::remove_dir(&odd).expect("removed");
        let deleted = probe.directory().expect("the old path");
        assert!(deleted.starts_with(path), "{deleted:?}");
        drop(handle);
        collect_until_exit(&mut rx).await;
    }

    /// Starts a write task on `w` with a fresh handle, and returns the
    /// handle, the task and what tells the reader that the task has ended: a
    /// value after a failed write, and being dropped otherwise.
    ///
    /// The task first runs at the test's first `.await`: tests run on one
    /// thread, so whatever the test sends before then is already waiting.
    fn writer<W: PaneWriter + 'static>(
        w: W,
    ) -> (PaneHandle, JoinHandle<()>, oneshot::Receiver<InputFailed>) {
        let (handle, io) = PaneHandle::starting(SIZE, INPUT_BACKLOG);
        let (hangup_tx, hangup_rx) = oneshot::channel();
        let (_, read_failed) = oneshot::channel();
        let task = tokio::spawn(write_task(w, io, read_failed, hangup_tx));
        (handle, task, hangup_rx)
    }

    /// Drops `handle` and waits for its write task to end.
    async fn ends(handle: PaneHandle, task: JoinHandle<()>) {
        drop(handle);
        timeout(GUARD, task)
            .await
            .expect("the task ends")
            .expect("the task does not panic");
    }

    /// What a [`Recording`] writer was asked to do.
    #[derive(Debug, PartialEq, Eq)]
    enum Did {
        Write(Vec<u8>),
        Resize(PtySize),
    }

    /// A writer that takes at most `most` bytes per write and records what
    /// it took and every resize, failing each resize when `refuse_resizes`.
    struct Recording {
        most: usize,
        refuse_resizes: bool,
        did: mpsc::UnboundedSender<Did>,
    }

    impl PaneWriter for Recording {
        fn write(&mut self, bytes: &[u8]) -> impl Future<Output = Result<usize, String>> + Send {
            // Recorded only when polled: a write dropped unpolled must have
            // written nothing, as the trait requires.
            std::future::poll_fn(move |_| {
                let n = bytes.len().min(self.most);
                let _ = self.did.send(Did::Write(bytes[..n].to_vec()));
                Poll::Ready(Ok(n))
            })
        }

        fn resize(&self, size: PtySize) -> Result<(), String> {
            let _ = self.did.send(Did::Resize(size));
            if self.refuse_resizes {
                return Err("the size was refused".to_owned());
            }
            Ok(())
        }
    }

    /// Sends `sizes`, then queues `writes`, to a fresh write task on a
    /// [`Recording`] writer that takes at most `most` bytes per write and
    /// accepts every resize, and checks that the writer does exactly
    /// `expected`, and nothing more once the handle drops.
    async fn assert_records(most: usize, sizes: &[Size], writes: &[&[u8]], expected: &[Did]) {
        let (did, records) = mpsc::unbounded_channel();
        let recording = Recording {
            most,
            refuse_resizes: false,
            did,
        };
        assert_records_of(recording, records, sizes, writes, expected).await;
    }

    /// [`assert_records`] on `recording`, whose records arrive on `records`.
    async fn assert_records_of(
        recording: Recording,
        mut records: mpsc::UnboundedReceiver<Did>,
        sizes: &[Size],
        writes: &[&[u8]],
        expected: &[Did],
    ) {
        let (handle, task, _hangup) = writer(recording);
        for &size in sizes {
            handle.size.send(size).expect("task is listening");
        }
        for bytes in writes {
            let queued = handle.input.write(bytes.to_vec());
            queued.expect("task is listening");
        }
        let mut recorded = Vec::new();
        for _ in expected {
            let record = timeout(GUARD, records.recv()).await;
            recorded.push(record.expect("record in time").expect("writer is alive"));
        }
        // A dropped handle ends the task before it applies anything more.
        ends(handle, task).await;
        assert_eq!(records.recv().await, None, "nothing more was done");
        assert_eq!(recorded, expected);
    }

    #[tokio::test]
    async fn a_burst_of_resizes_applies_only_the_last() {
        let sizes = [Size::new(100, 30), Size::new(90, 20)];
        let last = Did::Resize(PtySize { cols: 90, rows: 20 });
        assert_records(
            usize::MAX,
            &sizes,
            &[b"x"],
            &[last, Did::Write(b"x".to_vec())],
        )
        .await;
    }

    #[tokio::test]
    async fn a_resize_reaches_a_writer_with_nothing_to_write() {
        let resized = Did::Resize(PtySize {
            cols: 100,
            rows: 30,
        });
        assert_records(usize::MAX, &[Size::new(100, 30)], &[], &[resized]).await;
    }

    #[tokio::test]
    async fn a_failed_resize_leaves_the_pane_open() {
        let (did, records) = mpsc::unbounded_channel();
        let refusing = Recording {
            most: usize::MAX,
            refuse_resizes: true,
            did,
        };
        let expected = [
            Did::Resize(PtySize {
                cols: 100,
                rows: 30,
            }),
            Did::Write(b"x".to_vec()),
        ];
        assert_records_of(refusing, records, &[Size::new(100, 30)], &[b"x"], &expected).await;
    }

    #[tokio::test]
    async fn partial_writes_resume_where_they_stopped() {
        let pieces: [&[u8]; 4] = [b"hel", b"lo", b"wor", b"ld"];
        let expected = pieces.map(|piece| Did::Write(piece.to_vec()));
        assert_records(3, &[], &[b"hello", b"world"], &expected).await;
    }

    #[tokio::test]
    async fn writer_delivers_a_backlog_in_order() {
        let (did, mut records) = mpsc::unbounded_channel();
        let (handle, task, _hangup) = writer(Recording {
            most: 1000,
            refuse_resizes: false,
            did,
        });
        let chunks: Vec<Vec<u8>> = (0..257)
            .map(|i| format!("{i:04}").repeat(1024).into_bytes())
            .collect();
        for chunk in &chunks {
            handle
                .input
                .write(chunk.clone())
                .expect("task is listening");
        }
        let sent = chunks.concat();
        let mut written = Vec::new();
        while written.len() < sent.len() {
            let record = timeout(GUARD, records.recv()).await;
            match record.expect("record in time").expect("writer is alive") {
                Did::Write(bytes) => written.extend(bytes),
                Did::Resize(size) => panic!("unexpected resize to {size:?}"),
            }
        }
        assert!(written == sent, "the writes arrive whole and in order");
        ends(handle, task).await;
        assert_eq!(records.recv().await, None, "nothing more was done");
    }

    /// A writer that makes each write only once it is given a permit, then
    /// takes at most `most` bytes and records them, in the same poll: a
    /// write dropped while it waits for a permit has written nothing.
    struct Gated {
        most: usize,
        permits: mpsc::UnboundedReceiver<()>,
        did: mpsc::UnboundedSender<Vec<u8>>,
    }

    impl PaneWriter for Gated {
        async fn write(&mut self, bytes: &[u8]) -> Result<usize, String> {
            self.permits
                .recv()
                .await
                .ok_or_else(|| "no more permits".to_owned())?;
            let taken = &bytes[..bytes.len().min(self.most)];
            let _ = self.did.send(taken.to_vec());
            Ok(taken.len())
        }

        fn resize(&self, _: PtySize) -> Result<(), String> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_reply_queued_mid_write_follows_the_whole_write() {
        let paste = [b"\x1b[200~".as_slice(), &[b'p'; 64], b"\x1b[201~"].concat();
        let reply = b"\x1b[1;1R";
        let (permits, gate) = mpsc::unbounded_channel();
        let (did, mut records) = mpsc::unbounded_channel();
        let (handle, task, _hangup) = writer(Gated {
            most: 16,
            permits: gate,
            did,
        });
        handle
            .input
            .write(paste.clone())
            .expect("task is listening");
        let mut written = Vec::new();
        while written.len() < paste.len() + reply.len() {
            permits.send(()).expect("the writer holds the gate");
            let record = timeout(GUARD, records.recv()).await;
            let record = record.expect("record in time").expect("writer is alive");
            if written.is_empty() {
                assert_eq!(record, paste[..16], "the paste is part way in");
                handle
                    .input
                    .reply(reply.to_vec())
                    .expect("task is listening");
            }
            written.extend(record);
        }
        assert_eq!(written, [paste.as_slice(), reply].concat());
        ends(handle, task).await;
    }

    /// A writer whose first write signals that it started and then never
    /// completes, like a write to a child that is not reading. It reports
    /// every resize.
    struct Stalled {
        started: Option<oneshot::Sender<()>>,
        resized: mpsc::UnboundedSender<PtySize>,
    }

    impl PaneWriter for Stalled {
        async fn write(&mut self, _: &[u8]) -> Result<usize, String> {
            if let Some(started) = self.started.take() {
                let _ = started.send(());
            }
            std::future::pending().await
        }

        fn resize(&self, size: PtySize) -> Result<(), String> {
            let _ = self.resized.send(size);
            Ok(())
        }
    }

    /// Starts a write task on a [`Stalled`] writer and gives it a write to
    /// stall in. Returns the handle, the task, what the task drops to hang
    /// up the reader, and the sizes the writer applied, once the write has
    /// started.
    async fn stalled() -> (
        PaneHandle,
        JoinHandle<()>,
        oneshot::Receiver<InputFailed>,
        mpsc::UnboundedReceiver<PtySize>,
    ) {
        let (started_tx, started) = oneshot::channel();
        let (resized_tx, resized) = mpsc::unbounded_channel();
        let (handle, task, hangup) = writer(Stalled {
            started: Some(started_tx),
            resized: resized_tx,
        });
        handle.input.write(vec![0]).expect("task is listening");
        timeout(GUARD, started)
            .await
            .expect("the write starts in time")
            .expect("the write started");
        (handle, task, hangup, resized)
    }

    #[tokio::test]
    async fn dropping_handle_ends_a_pane_blocked_in_a_write() {
        // Dropping before the write starts could let the task skip it.
        let (handle, task, hangup, _resized) = stalled().await;
        ends(handle, task).await;
        assert!(hangup.await.is_err(), "the reader is told to let go");
    }

    #[tokio::test]
    async fn a_resize_reaches_a_writer_stuck_in_a_write() {
        let (handle, task, _hangup, mut resized) = stalled().await;
        handle
            .size
            .send(Size::new(100, 30))
            .expect("task is listening");
        let size = timeout(GUARD, resized.recv())
            .await
            .expect("resize in time");
        assert_eq!(
            size,
            Some(PtySize {
                cols: 100,
                rows: 30
            })
        );
        assert!(!task.is_finished(), "the write is still waiting");
        ends(handle, task).await;
    }

    #[tokio::test]
    async fn exits_when_a_background_job_keeps_the_pty_open() {
        let (_handle, mut rx) = start(sh("sleep 5 & printf done"));
        assert!(collect_until_exit(&mut rx).await.contains("done"));
    }

    /// A reader that always has output ready, like a PTY whose descendant
    /// writes faster than the server drains it.
    struct Flooding;

    impl PaneReader for Flooding {
        fn read(&mut self, buf: &mut [u8]) -> impl Future<Output = std::io::Result<usize>> + Send {
            buf.fill(b'y');
            std::future::ready(Ok(buf.len()))
        }
    }

    #[tokio::test]
    async fn exits_when_a_descendant_never_stops_writing() {
        let child = tokio::process::Command::new("/bin/sh")
            .args(["-c", "exit 0"])
            .spawn()
            .expect("spawn succeeds");
        let (events, mut rx) = mpsc::channel(64);
        let (_hangup_tx, hangup_rx) = oneshot::channel();
        tokio::spawn(reading(Flooding, child, events, hangup_rx));
        // Output is discarded: the flood never ends, so keeping it would
        // exhaust memory before the guard could report the hang.
        let after_output = async {
            loop {
                match rx.recv().await {
                    Some(PaneEvent::Output { .. }) => {}
                    other => return other,
                }
            }
        };
        let last = timeout(GUARD, after_output).await.expect("the pane exits");
        assert!(matches!(last, Some(PaneEvent::Exited { pane: PANE, .. })));
    }

    /// A reader that always has four bytes ready and counts its reads.
    struct Counting(Arc<AtomicUsize>);

    impl PaneReader for Counting {
        fn read(&mut self, buf: &mut [u8]) -> impl Future<Output = std::io::Result<usize>> + Send {
            self.0.fetch_add(1, Ordering::SeqCst);
            buf[..4].fill(b'y');
            std::future::ready(Ok(4))
        }
    }

    /// The read task of [`PANE`], with no write task to tell of a failed read.
    fn reading<R: PaneReader>(
        reader: R,
        child: Child,
        events: mpsc::Sender<PaneEvent>,
        hangup: oneshot::Receiver<InputFailed>,
    ) -> impl Future<Output = ()> {
        let (read_failed, _) = oneshot::channel();
        read_task(PANE, reader, child, events, hangup, read_failed)
    }

    /// Polls `task` once, without a waker: the tests poll again by hand.
    fn poll_once<F: Future + ?Sized>(task: Pin<&mut F>) -> Poll<F::Output> {
        task.poll(&mut Context::from_waker(Waker::noop()))
    }

    #[tokio::test]
    async fn the_reader_reads_again_only_once_its_read_is_fed() {
        let child = tokio::process::Command::new("/bin/sleep")
            .arg("30")
            .kill_on_drop(true)
            .spawn()
            .expect("spawn succeeds");
        let reads = Arc::new(AtomicUsize::new(0));
        let (events, mut rx) = mpsc::channel(64);
        let (_hangup_tx, hangup_rx) = oneshot::channel();
        let reader = Counting(Arc::clone(&reads));
        let mut task = pin!(reading(reader, child, events, hangup_rx));

        assert!(poll_once(task.as_mut()).is_pending());
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        let Ok(PaneEvent::Output { next, .. }) = rx.try_recv() else {
            panic!("the first read is sent");
        };

        assert!(poll_once(task.as_mut()).is_pending());
        assert_eq!(
            reads.load(Ordering::SeqCst),
            1,
            "no read while one is unfed"
        );
        assert!(rx.try_recv().is_err());

        drop(next);
        assert!(poll_once(task.as_mut()).is_pending());
        assert_eq!(reads.load(Ordering::SeqCst), 2);
        assert!(matches!(rx.try_recv(), Ok(PaneEvent::Output { .. })));
    }

    /// A reader that hands out the chunks sent to it, one per read, and
    /// reaches EOF once their sender is gone.
    struct Chunks(mpsc::UnboundedReceiver<Vec<u8>>);

    impl PaneReader for Chunks {
        async fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let Some(chunk) = self.0.recv().await else {
                return Ok(0);
            };
            buf[..chunk.len()].copy_from_slice(&chunk);
            Ok(chunk.len())
        }
    }

    /// A read task, fed by [`Chunks`], for a pane whose process has
    /// already exited, so it is draining.
    struct Draining {
        chunks: mpsc::UnboundedSender<Vec<u8>>,
        task: Pin<Box<dyn Future<Output = ()>>>,
        _hangup: oneshot::Sender<InputFailed>,
    }

    impl Draining {
        async fn start(events: mpsc::Sender<PaneEvent>) -> Self {
            let (chunks, reader) = mpsc::unbounded_channel();
            let (hangup, hangup_rx) = oneshot::channel();
            let child = an_exited_child().await;
            let mut pane = Self {
                chunks,
                task: Box::pin(reading(Chunks(reader), child, events, hangup_rx)),
                _hangup: hangup,
            };
            assert!(pane.poll().is_pending(), "the drain starts");
            pane
        }

        fn poll(&mut self) -> Poll<()> {
            poll_once(self.task.as_mut())
        }

        /// Gives the reader `chunk` to hand out on its next read.
        fn write(&self, chunk: &[u8]) {
            self.chunks
                .send(chunk.to_vec())
                .expect("reader is listening");
        }

        /// Feeds the read `next` belongs to, writes `chunk`, and checks the
        /// task reads and sends it rather than ending the pane.
        fn assert_reads_on(
            &mut self,
            next: NextRead,
            rx: &mut mpsc::Receiver<PaneEvent>,
            chunk: &[u8],
        ) {
            self.write(chunk);
            drop(next);
            let _ = self.poll();
            match rx.try_recv() {
                Ok(PaneEvent::Output { bytes, .. }) => assert_eq!(bytes, chunk),
                other => panic!("expected the next read, got {other:?}"),
            }
        }
    }

    /// Takes the read the task has sent, checks it holds `expected`, and
    /// returns its [`NextRead`], unfed.
    fn take_output(rx: &mut mpsc::Receiver<PaneEvent>, expected: &[u8]) -> NextRead {
        let Ok(PaneEvent::Output { bytes, next, .. }) = rx.try_recv() else {
            panic!("a read is sent");
        };
        assert_eq!(bytes, expected);
        next
    }

    #[tokio::test(start_paused = true)]
    async fn time_waiting_for_a_read_to_be_fed_does_not_count_against_the_exit_drain() {
        let (events, mut rx) = mpsc::channel(64);
        let mut pane = Draining::start(events).await;

        pane.write(b"one");
        assert!(pane.poll().is_pending());
        let next = take_output(&mut rx, b"one");

        tokio::time::advance(EXIT_DRAIN * 2).await;
        pane.assert_reads_on(next, &mut rx, b"two");
    }

    #[tokio::test(start_paused = true)]
    async fn time_waiting_for_room_in_the_inbox_does_not_count_against_the_exit_drain() {
        const OTHER: PaneId = PaneId(9);
        let (events, mut rx) = mpsc::channel(1);
        events
            .try_send(PaneEvent::Exited {
                pane: OTHER,
                exit: PaneExit::Status(0),
            })
            .expect("the inbox has room");
        let mut pane = Draining::start(events).await;

        pane.write(b"one");
        assert!(pane.poll().is_pending(), "the send waits for room");
        tokio::time::advance(EXIT_DRAIN * 2).await;
        assert!(matches!(
            rx.try_recv(),
            Ok(PaneEvent::Exited { pane: OTHER, .. })
        ));

        assert!(pane.poll().is_pending(), "sent, and waiting to be fed");
        let next = take_output(&mut rx, b"one");
        pane.assert_reads_on(next, &mut rx, b"two");
    }

    #[tokio::test]
    async fn closing_a_pane_whose_output_has_ended_still_kills_its_process() {
        let (_, no_chunks) = mpsc::unbounded_channel();
        let (events, mut rx) = mpsc::channel(64);
        let (hangup_tx, hangup_rx) = oneshot::channel();
        let mut task = pin!(reading(Chunks(no_chunks), sleeper(true), events, hangup_rx));
        assert!(
            poll_once(task.as_mut()).is_pending(),
            "output has ended but the process runs on"
        );
        drop(hangup_tx);
        timeout(GUARD, task)
            .await
            .expect("the process is killed, not waited for");
        assert!(matches!(
            rx.try_recv(),
            Ok(PaneEvent::Exited {
                pane: PANE,
                exit: PaneExit::Signal(9)
            })
        ));
    }

    #[tokio::test]
    async fn closing_a_pane_kills_the_process_group_of_a_leader_that_ignores_hangup() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = fifo(dir.path());
        let held = reading_end(&path);
        // The background job stays in the leader's group (no job control in
        // `sh -c`) and inherits the ignored SIGHUP. It prints `R` only once its
        // redirection holds the FIFO, and only its death closes it.
        let script = format!(
            "trap '' HUP; {{ printf R; sleep 30; }} 3>'{}' & wait",
            path.display()
        );
        let (handle, mut rx) = start(sh(&script));
        collect(&mut rx, Some("R")).await;
        let all_closed = closed(held);
        drop(handle);
        collect_until_exit(&mut rx).await;
        let read = timeout(GUARD, all_closed).await;
        assert_eq!(
            read.expect("every writer closes the FIFO")
                .expect("the watcher reports")
                .expect("read the FIFO"),
            0
        );
    }

    /// A child that has exited and whose exit has already been waited for.
    async fn an_exited_child() -> Child {
        let mut child = tokio::process::Command::new("/bin/sh")
            .args(["-c", "exit 0"])
            .spawn()
            .expect("spawn succeeds");
        child.wait().await.expect("the child exits");
        child
    }

    fn sleeper(own_group: bool) -> Child {
        let mut command = tokio::process::Command::new("/bin/sleep");
        command.arg("1000").kill_on_drop(true);
        if own_group {
            command.process_group(0);
        }
        command.spawn().expect("spawn sleep")
    }

    #[tokio::test(start_paused = true)]
    async fn a_leader_that_outlasts_the_grace_is_killed_and_reaped() {
        let mut child = sleeper(true);
        let start = Instant::now();
        let status = reap(&mut child, None).await.expect("reaped");
        assert_eq!(start.elapsed(), TEARDOWN_GRACE);
        assert_eq!(status.signal(), Some(Signal::KILL.as_raw()));
    }

    #[tokio::test]
    async fn a_leader_outside_its_own_group_is_still_killed() {
        let mut child = sleeper(false);
        let status = timeout(GUARD, reap(&mut child, None))
            .await
            .expect("the leader is killed, not waited for")
            .expect("reaped");
        assert_eq!(status.signal(), Some(Signal::KILL.as_raw()));
    }

    #[tokio::test(start_paused = true)]
    async fn a_leader_that_has_exited_is_reaped_without_the_grace() {
        let mut child = an_exited_child().await;
        let start = Instant::now();
        let status = reap(&mut child, None).await.expect("reaped");
        assert_eq!(start.elapsed(), Duration::ZERO);
        assert!(status.success());
    }

    #[tokio::test]
    async fn env_and_cwd_are_applied() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut pane = sh(r#"printf "%s %s" "$FLUMMUX_PANE" "$PWD""#);
        pane.cwd = StartDir::Named(dir.path().to_owned());
        pane.env = vec![("FLUMMUX_PANE".to_owned(), "%3".to_owned())];
        let (_handle, mut rx) = start(pane);
        let out = collect_until_exit(&mut rx).await;
        let expected = format!("%3 {}", dir.path().display());
        assert_eq!(out.trim_end(), expected);
    }

    #[tokio::test]
    async fn a_pane_gets_its_sessions_client_variables() {
        let mut pane = sh(r#"printf '[%s|%s|%s|%s]' \
            "${SSH_AUTH_SOCK-none}" "${DISPLAY-none}" "${SSH_CONNECTION-none}" \
            "${XAUTHORITY-none}""#);
        pane.environment = Some(ClientEnvironment::read(|name| match name {
            "SSH_AUTH_SOCK" => Some("/one".into()),
            "DISPLAY" => Some(OsString::new()),
            "SSH_CONNECTION" => Some(OsString::from_vec(vec![0xff])),
            _ => None,
        }));
        let (_handle, mut rx) = start(pane);
        let out = collect_until_exit(&mut rx).await;
        assert_eq!(out.trim_end(), "[/one||\u{fffd}|none]");
    }

    #[tokio::test]
    async fn a_pane_whose_directory_is_gone_starts_at_home() {
        let home = tempfile::tempdir().expect("tempdir");
        let mut pane = spec(&["/usr/bin/printenv", "PWD"]);
        pane.cwd = StartDir::Remembered(Some(home.path().join("gone")));
        pane.home = Some(home.path().to_owned());
        let (_handle, mut rx) = start(pane);
        let out = collect_until_exit(&mut rx).await;
        assert_eq!(Path::new(out.trim_end()), home.path());
    }

    #[test]
    fn a_failed_start_blames_the_directory_only_when_it_is_unusable() {
        let dir = tempfile::tempdir().expect("tempdir");
        let failed = || flummux_pty::PtyError::Spawn(std::io::ErrorKind::NotFound.into());
        let gone = start_error(failed(), &dir.path().join("gone"));
        assert!(matches!(gone, SpawnError::Directory { .. }), "{gone:?}");
        let usable = start_error(failed(), dir.path());
        assert!(matches!(usable, SpawnError::Pty(_)), "{usable:?}");
    }

    #[tokio::test]
    async fn the_spawner_and_each_pane_hold_the_teardown_channel_open() {
        let (events, _rx) = mpsc::channel(64);
        let (teardowns, mut reaped) = mpsc::channel(1);
        let spawner = PtySpawner::new(events, teardowns);
        let (handle, start) = a_start(spec(&["/bin/cat"]));
        let _probe = spawner.spawn(start).expect("spawn succeeds");
        // The handle goes once the process runs, like a pane closed by a
        // shutdown that its start outlasted.
        drop(handle);
        drop(spawner);
        assert!(
            matches!(reaped.try_recv(), Err(TryRecvError::Empty)),
            "the pane still holds it"
        );
        assert!(
            timeout(GUARD, reaped.recv())
                .await
                .expect("the pane is reaped")
                .is_none()
        );
    }

    #[test]
    fn empty_argv_is_rejected() {
        let (events, _rx) = mpsc::channel(1);
        let (teardowns, _) = mpsc::channel(1);
        let (_handle, start) = a_start(spec(&[]));
        let result = PtySpawner::new(events, teardowns).spawn(start);
        assert!(matches!(result, Err(SpawnError::EmptyCommand)));
    }

    /// Why `start` was refused, checking that it started no process.
    fn refused_start(start: PaneStart) -> SpawnError {
        let (events, _rx) = mpsc::channel(1);
        let (teardowns, mut reaped) = mpsc::channel::<()>(1);
        let refused = PtySpawner::new(events, teardowns).spawn(start);
        // A pane that started would hold the teardown channel open.
        assert!(matches!(reaped.try_recv(), Err(TryRecvError::Disconnected)));
        refused.expect_err("the start is refused")
    }

    #[test]
    fn a_pane_closed_before_its_start_runs_nothing() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let marker = dir.path().join("ran");
        let (handle, start) = a_start(sh(&format!("touch '{}'", marker.display())));
        drop(handle);
        let refused = refused_start(start);
        assert!(matches!(refused, SpawnError::Closed), "{refused:?}");
        assert!(!marker.exists());
    }

    #[test]
    fn a_pane_closed_while_its_directory_is_resolved_does_not_start() {
        let (handle, start) = a_start(spec(&["/bin/cat"]));
        let (_, _, _, mut io) = start.open().expect("a command to run");
        let resolved = resolve_while_open(&mut io.alive, || {
            drop(handle);
            Ok(PathBuf::from("/"))
        });
        assert!(matches!(resolved, Err(SpawnError::Closed)), "{resolved:?}");
    }

    #[tokio::test]
    async fn a_named_directory_that_is_gone_starts_nothing() {
        let home = tempfile::tempdir().expect("tempdir");
        let mut pane = spec(&["/bin/cat"]);
        pane.cwd = StartDir::Named(home.path().join("gone"));
        pane.home = Some(home.path().to_owned());
        let (_handle, start) = a_start(pane);
        let refused = refused_start(start);
        assert!(
            matches!(refused, SpawnError::Directory { .. }),
            "{refused:?}"
        );
    }

    #[tokio::test]
    async fn missing_binary_is_an_error_not_a_panic() {
        let (events, _rx) = mpsc::channel(8);
        let (teardowns, _) = mpsc::channel(1);
        let (_handle, start) = a_start(spec(&["/nonexistent"]));
        let result = PtySpawner::new(events, teardowns).spawn(start);
        assert!(matches!(result, Err(SpawnError::Pty(_))), "{result:?}");
    }
}
