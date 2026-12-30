//! The server's front door: single-instance locking, the Unix socket, and a
//! task per connection that feeds the state actor.

use std::fs::{File, OpenOptions, Permissions};
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use flummux_protocol::{
    ClientMessage, CodecError, HandshakeError, SERVER_VAR, SocketError, SocketPaths,
    ensure_private_dir, read_message, server_handshake, server_var, write_message,
};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::{FlockOperation, flock};
use rustix::io::Errno;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf, pipe};
use tokio::net::{UnixListener, UnixStream};
use tokio::signal::unix::{Signal, SignalKind, signal};
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, timeout, timeout_at};

use crate::event_loop::{
    INBOX, OUTBOX, Outlet, Pending, PendingGuard, StateMsg, pty_state, run_state,
    tick_while_animating,
};
use crate::job::{RunsStop, runs};
use crate::model::ClientId;
use crate::outbox::{self, OutboxReceiver};
use crate::peer::Lineage;
use crate::pty::TEARDOWN_GRACE;
use crate::settings::{ConfigLoader, LoadError, LoadedConfig, ServerConfig};

/// How long a new connection has to say `Hello`. Only a guard so a silent
/// connection cannot hold a task and a descriptor forever.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
/// How long to pause after a failed `accept`.
const ACCEPT_BACKOFF: Duration = Duration::from_millis(100);
/// How long a stopping server waits, all told, for its connections to write
/// their last messages, its panes' processes to be reaped and its status and
/// notification commands to be stopped. The waits run together against it.
/// Bounded so a stuck peer or a process that cannot be killed cannot keep a
/// dead server alive; longer than [`TEARDOWN_GRACE`], so a pane that ignores
/// the hang-up is still killed in time.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);
const _: () = assert!(TEARDOWN_GRACE.as_millis() < SHUTDOWN_TIMEOUT.as_millis());

/// How to run a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServeOptions {
    /// Where the socket, lock and log files live.
    pub paths: SocketPaths,
    /// The resolved configuration.
    pub config: ServerConfig,
    /// What `config` came from, and what `source-file` loads with.
    pub loader: ConfigLoader,
    /// Whether stdin is a pipe that the client that started this server
    /// closes once it is connected to a server, this one or another.
    pub starter_on_stdin: bool,
}

impl ServeOptions {
    /// Options for a server at `paths` with the configuration `loader`
    /// loads.
    ///
    /// # Errors
    ///
    /// [`LoadError`] if the configuration cannot be loaded.
    pub fn load(paths: SocketPaths, loader: ConfigLoader) -> Result<ServeOptions, LoadError> {
        let LoadedConfig { config, .. } = loader.load()?;
        Ok(ServeOptions {
            paths,
            config,
            loader,
            starter_on_stdin: false,
        })
    }
}

/// How [`serve`] ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServeOutcome {
    /// The server ran until it had nothing left, or was told to stop.
    Finished,
    /// Another server holds the lock for these paths; nothing was changed.
    AlreadyRunning,
    /// The client that started this server needs it no more; nothing was
    /// served.
    NotNeeded,
}

/// Why [`serve`] could not run.
#[derive(Debug, thiserror::Error)]
pub enum ServeError {
    /// The socket directory is missing, unsafe or unusable.
    #[error(transparent)]
    Socket(#[from] SocketError),
    /// The lock file could not be opened or locked.
    #[error("cannot take the server lock")]
    Lock(#[source] io::Error),
    /// The socket could not be created.
    #[error("cannot listen on the server socket")]
    Bind(#[source] io::Error),
}

/// Runs a server on `opts.paths` until no sessions or clients remain, until
/// SIGTERM or SIGINT, or until a kill-server. SIGHUP is ignored. Before
/// returning it waits, for at most 2 s in all, for its clients to be told, its
/// panes' processes to be reaped and the process groups of its status and
/// notification commands to be killed.
///
/// Only one server runs per set of paths: the lock file decides which, and
/// only its holder touches the socket. With `opts.starter_on_stdin`, the
/// holder serves only if the client that started it still needs a server, and
/// it also ends if that client goes and nobody has come.
///
/// # Latency
///
/// Drive this with `Runtime::block_on`, as the `flummux` binary does, not as
/// a task spawned on a worker. The state task wakes pane writers in the
/// middle of a batch, and a task woken from a worker waits in that worker's
/// LIFO slot, which other workers cannot steal, until the batch ends (up to
/// `MAX_FRAME_GAP` plus a render). From a keystroke being handled to its
/// bytes on the PTY, p99 was under 0.6 ms under `block_on` and 17.6 ms with
/// `serve` spawned on a worker (the #36 REP flood at 500x200). This is
/// documented, not enforced.
///
/// # Errors
///
/// [`ServeError`] if the directory is unsafe or the lock or socket cannot be
/// set up. Nothing a client or pane does makes this fail.
pub async fn serve(opts: ServeOptions) -> Result<ServeOutcome, ServeError> {
    let ServeOptions {
        paths,
        config,
        loader,
        starter_on_stdin,
    } = opts;
    ensure_private_dir(&paths.dir, rustix::process::getuid().as_raw())?;
    let Some(lock) = take_lock(&paths.lock)? else {
        tracing::info!(socket = %paths.socket.display(), "a server is already running");
        return Ok(ServeOutcome::AlreadyRunning);
    };
    // Only under the lock: a server that served the starter may hold it until
    // just before, so an earlier look could find the pipe still open.
    if starter_on_stdin && polled(rustix::stdio::stdin()).contains(PollFlags::HUP) {
        tracing::info!("the client that started this server is served or gone");
        return Ok(ServeOutcome::NotNeeded);
    }
    let handlers = SignalHandlers::install();
    let (listener, claim) = listen(&paths.socket, lock)?;
    tracing::info!(socket = %paths.socket.display(), "listening");
    let (inbox, rx) = mpsc::channel(INBOX);
    let env = pane_env(&paths.socket);
    let warnings = config.warnings();
    let (teardowns, panes) = mpsc::channel(1);
    let mut state = pty_state(config, env, loader, &inbox, teardowns);
    state.hold_start_warnings(warnings);
    let signals = tokio::spawn(forward_signals(handlers, inbox.clone()));
    let (animating, animating_rx) = watch::channel(false);
    tokio::spawn(tick_while_animating(inbox.clone(), animating_rx));
    let pending = Pending::default();
    let (live, drained) = mpsc::channel(1);
    let (stop_runs, runs) = runs();
    let outlet = Outlet {
        inbox: inbox.downgrade(),
        runs,
    };
    tokio::select! {
        () = run_state(state, rx, pending.clone(), animating, outlet) => {}
        () = accept_loop(&listener, inbox, &pending, &live, starter_gone(starter_on_stdin)) => {}
    }
    signals.abort();
    // Stop accepting before the socket goes, then let the lock go last.
    drop(listener);
    let deadline = Instant::now() + SHUTDOWN_TIMEOUT;
    tokio::join!(
        drain(live, drained, deadline),
        panes_reaped(panes, deadline),
        release_after_status_runs(stop_runs, claim, deadline)
    );
    tracing::info!("server finished");
    Ok(ServeOutcome::Finished)
}

/// Waits, until `deadline` at most, for every connection task to end.
///
/// The state's last act on shutdown is queueing a farewell for each client;
/// the connection tasks write it. Returning before they have would let the
/// runtime drop them first, and clients would see a lost server instead of
/// the server exiting.
async fn drain(live: mpsc::Sender<()>, drained: mpsc::Receiver<()>, deadline: Instant) {
    // Only the connections' clones may keep the channel open.
    drop(live);
    if !ended_by(drained, deadline).await {
        tracing::warn!("connections still open after the shutdown grace period");
    }
}

/// Waits, until `deadline` at most, for every pane's process to be reaped.
///
/// Dropping the state starts each pane's teardown: a hang-up, then a kill
/// after [`TEARDOWN_GRACE`]. Returning before it finishes would let the
/// runtime cancel it, leaving a process that ignores the hang-up running.
async fn panes_reaped(panes: mpsc::Receiver<()>, deadline: Instant) {
    if !ended_by(panes, deadline).await {
        tracing::warn!("pane processes still running after the shutdown grace period");
    }
}

/// Stops the runs of status and notification commands, waits until `deadline`
/// at most for each one to have ended, its process group killed, and then
/// releases the server's name with `claim`, even if one has not ended by then. The runtime drops the tasks of a
/// server that has stopped without waiting for them, so a run still going when
/// the process exited would leave its group running. A run inherits `FLUMMUX`,
/// so one still going once the name is free could reach the next server to
/// take it.
async fn release_after_status_runs(stop: RunsStop, claim: Claim, deadline: Instant) {
    if !stop.stop_by(deadline).await {
        tracing::warn!("commands still running after the shutdown grace period");
    }
    drop(claim);
}

/// Whether every sender of `holders` was dropped by `deadline`. Nothing is
/// ever sent on such a channel: it is held only to be dropped.
async fn ended_by(mut holders: mpsc::Receiver<()>, deadline: Instant) -> bool {
    timeout_at(deadline, holders.recv()).await.is_ok()
}

/// Holds the server lock while the socket exists. Dropping it removes the
/// socket first and only then releases the lock, so a server starting next
/// never sees our socket without being able to take the lock.
struct Claim {
    socket: PathBuf,
    /// Closing the descriptor releases the `flock`. The file itself stays:
    /// deleting it would let another server lock a fresh file while this one
    /// still held the old.
    _lock: File,
}

impl Drop for Claim {
    fn drop(&mut self) {
        match std::fs::remove_file(&self.socket) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => tracing::warn!(%err, "cannot remove the server socket"),
        }
    }
}

/// Takes the exclusive lock at `path`, or `None` if another server holds it.
fn take_lock(path: &Path) -> Result<Option<File>, ServeError> {
    // std opens with close-on-exec, so panes never inherit the lock: a pane
    // outliving the server must not keep the next one from starting.
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(path)
        .map_err(ServeError::Lock)?;
    match flock(&file, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(Some(file)),
        Err(Errno::WOULDBLOCK) => Ok(None),
        Err(err) => Err(ServeError::Lock(err.into())),
    }
}

/// What the kernel reports about `fd` now: whether it can be read or
/// accepted from, and whether its other end is closed.
fn polled(fd: impl AsFd) -> PollFlags {
    // macOS reports a hang-up only when some event is asked for.
    let mut fds = [PollFd::new(&fd, PollFlags::IN)];
    match poll(&mut fds, Some(&Timespec::default())) {
        Ok(_) => fds[0].revents(),
        Err(err) => {
            tracing::warn!(%err, "cannot poll a descriptor");
            PollFlags::empty()
        }
    }
}

/// Replaces whatever is at `socket` (a crashed server's leftover: the lock
/// proves nobody is serving it) with a new listening socket.
fn listen(socket: &Path, lock: File) -> Result<(UnixListener, Claim), ServeError> {
    match std::fs::remove_file(socket) {
        Ok(()) => tracing::info!(socket = %socket.display(), "replaced a stale socket"),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(ServeError::Bind(err)),
    }
    let listener = UnixListener::bind(socket).map_err(ServeError::Bind)?;
    let claim = Claim {
        socket: socket.to_path_buf(),
        _lock: lock,
    };
    std::fs::set_permissions(socket, Permissions::from_mode(0o600)).map_err(ServeError::Bind)?;
    Ok((listener, claim))
}

/// Variables every pane gets, so programs in it can find this server.
fn pane_env(socket: &Path) -> Vec<(String, String)> {
    vec![(
        SERVER_VAR.to_owned(),
        server_var(socket, std::process::id()),
    )]
}

/// Handlers for the signals the server reacts to.
///
/// Installed before the socket is bound, so no client can reach a server
/// that a SIGTERM would still kill outright.
struct SignalHandlers {
    term: Signal,
    int: Signal,
    hup: Signal,
}

impl SignalHandlers {
    /// Installs the handlers, or returns `None` (and logs why) if the runtime
    /// refuses any of them.
    fn install() -> Option<SignalHandlers> {
        let handlers = (
            signal(SignalKind::terminate()),
            signal(SignalKind::interrupt()),
            signal(SignalKind::hangup()),
        );
        if let (Ok(term), Ok(int), Ok(hup)) = handlers {
            return Some(SignalHandlers { term, int, hup });
        }
        tracing::warn!("cannot install signal handlers; signals will not stop the server cleanly");
        None
    }
}

/// Turns SIGTERM and SIGINT into an orderly shutdown and swallows SIGHUP.
///
/// SIGHUP is handled rather than set to "ignore", because an ignored signal
/// stays ignored across `exec`: panes would inherit it and survive the hang-up
/// that ends them.
async fn forward_signals(handlers: Option<SignalHandlers>, inbox: mpsc::Sender<StateMsg>) {
    let Some(SignalHandlers {
        mut term,
        mut int,
        mut hup,
    }) = handlers
    else {
        return;
    };
    loop {
        tokio::select! {
            _ = term.recv() => break,
            _ = int.recv() => break,
            got = hup.recv() => match got {
                Some(()) => tracing::debug!("SIGHUP ignored"),
                // The runtime is shutting down.
                None => return,
            },
        }
    }
    tracing::info!("signal received; shutting down");
    if inbox.send(StateMsg::Shutdown).await.is_err() {
        tracing::debug!("state already stopped");
    }
}

/// Accepts connections forever, giving each a new id and its own task.
///
/// Once `starter` ends, tells the state that the client that started this
/// server is gone, but only after accepting every connection made before
/// that: one of them may be that client's own.
async fn accept_loop(
    listener: &UnixListener,
    inbox: mpsc::Sender<StateMsg>,
    pending: &Pending,
    live: &mpsc::Sender<()>,
    starter: impl Future<Output = ()>,
) {
    let mut next = 0;
    let mut accept = async || {
        accept_one(listener, ClientId(next), &inbox, pending, live).await;
        next += 1;
    };
    tokio::pin!(starter);
    loop {
        tokio::select! {
            () = accept() => {}
            () = &mut starter => break,
        }
    }
    // The runtime may not have seen yet that they are waiting, so it is the
    // kernel that is asked.
    while polled(listener).contains(PollFlags::IN) {
        accept().await;
    }
    if inbox.send(StateMsg::StarterGone).await.is_err() {
        tracing::debug!("state already stopped");
    }
    loop {
        accept().await;
    }
}

/// Accepts the next connection as `client` and gives it its own task, or
/// pauses if that fails.
///
/// May be dropped while it waits: nothing is awaited once a connection is
/// accepted, so none is lost.
async fn accept_one(
    listener: &UnixListener,
    client: ClientId,
    inbox: &mpsc::Sender<StateMsg>,
    pending: &Pending,
    live: &mpsc::Sender<()>,
) {
    match listener.accept().await {
        Ok((stream, _)) => {
            let guard = pending.enter(inbox);
            tokio::spawn(connection(
                client,
                stream,
                inbox.clone(),
                guard,
                live.clone(),
            ));
        }
        Err(err) => {
            tracing::warn!(%err, "accept failed");
            // Errors such as running out of descriptors recur at once;
            // pausing keeps them from becoming a hot loop.
            tokio::time::sleep(ACCEPT_BACKOFF).await;
        }
    }
}

/// Returns once the client that started this server has closed its end of the
/// pipe that is stdin. Never returns if the server was not started so
/// (`on_stdin` is false), or if stdin cannot be watched, which is logged.
async fn starter_gone(on_stdin: bool) {
    if on_stdin {
        let ended = match rustix::stdio::stdin().try_clone_to_owned() {
            Ok(pipe) => closed(pipe).await,
            Err(err) => Err(err),
        };
        match ended {
            Ok(()) => return,
            Err(err) => tracing::warn!(%err, "cannot watch the client that started this server"),
        }
    }
    std::future::pending::<()>().await;
}

/// Waits until the other end of `pipe` is closed, dropping what is written to
/// it.
///
/// # Errors
///
/// Fails if `pipe` is not the reading end of a pipe, or cannot be read.
async fn closed(pipe: OwnedFd) -> io::Result<()> {
    let mut pipe = pipe::Receiver::from_owned_fd(pipe)?;
    tokio::io::copy(&mut pipe, &mut tokio::io::sink()).await?;
    Ok(())
}

/// Runs one connection: the handshake, then requests in and replies out
/// until either side stops. A client that hangs up stops once everything it
/// had sent is read, even if a reply to it fails first. Only a client that
/// completes the handshake is registered with the state. `pending` is
/// released once registration is in the inbox, or on any early return.
/// `_live` is only held, so that [`serve`] can tell when the task has ended.
async fn connection(
    client: ClientId,
    mut stream: UnixStream,
    inbox: mpsc::Sender<StateMsg>,
    pending: PendingGuard,
    _live: mpsc::Sender<()>,
) {
    // As early as can be, while the process that connected is still there.
    let peer = Lineage::of_peer(&stream);
    match timeout(HANDSHAKE_TIMEOUT, server_handshake(&mut stream)).await {
        Ok(Ok(())) => {}
        Ok(Err(HandshakeError::Closed)) => {
            tracing::debug!(%client, "closed before the handshake");
            return;
        }
        Ok(Err(err)) => {
            tracing::warn!(%client, %err, "handshake failed; closing");
            return;
        }
        Err(_) => {
            tracing::warn!(%client, "handshake timed out; closing");
            return;
        }
    }
    let (tx, outbox) = outbox::channel(OUTBOX);
    if inbox
        .send(StateMsg::ClientConnected { client, tx, peer })
        .await
        .is_err()
    {
        return;
    }
    drop(pending);
    tracing::debug!(%client, "connected");
    let (read, write) = stream.into_split();
    let (written, replies) = watch::channel(0);
    // Whichever direction ends first ends the connection: the other half is
    // dropped with it, which closes the socket.
    tokio::select! {
        () = read_requests(client, read, &inbox, replies) => {}
        () = write_replies(client, write, outbox, &inbox, written) => {}
    }
    if inbox.send(StateMsg::ClientGone { client }).await.is_err() {
        tracing::debug!(%client, "state already stopped");
    }
}

/// Passes requests to the state until the client leaves or sends something
/// unreadable.
///
/// The state answers each `Command` and each agent read exactly once, and
/// such an answer can carry megabytes: a command's output, a capture or a
/// listing. [`outbox::is_answered`] says which requests those are. After
/// passing one on, the next request is read only once `replies`, the count
/// of answers settled (written to the socket, or refused by a full outbox),
/// has caught up: a client that sends them without reading the answers has
/// at most one waiting in its outbox. Ends if the writer goes first, as it
/// does when the state drops the client. Once the state has stopped, it reads
/// no more and ends with the writer.
async fn read_requests(
    client: ClientId,
    mut read: OwnedReadHalf,
    inbox: &mpsc::Sender<StateMsg>,
    mut replies: watch::Receiver<u64>,
) {
    let mut answers: u64 = 0;
    loop {
        match read_message::<_, ClientMessage>(&mut read).await {
            Ok(Some(msg)) => {
                let answered = outbox::is_answered(&msg);
                if inbox
                    .send(StateMsg::ClientRequest { client, msg })
                    .await
                    .is_err()
                {
                    // Ending before the writer would end the connection, and
                    // with it the writing of what the state queued before it
                    // stopped.
                    let _ = replies.wait_for(|_| false).await;
                    return;
                }
                if answered {
                    answers += 1;
                    if replies
                        .wait_for(|&written| written >= answers)
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
            }
            Ok(None) => {
                tracing::debug!(%client, "disconnected");
                return;
            }
            Err(err) => {
                tracing::warn!(%client, %err, "unreadable message; closing the connection");
                return;
            }
        }
    }
}

/// Writes the client's outbox to it, publishing in `written` how many
/// answers ([`outbox::is_answered`]) are settled after each write. Ends
/// when the state drops the outbox, after everything already queued has
/// been written, or when a write fails for another reason than the client
/// having hung up.
///
/// Once the client has hung up, the outbox is emptied unwritten: ending here
/// would end the connection, and with it the reading of what the client sent
/// before it left. The reader finds the end of the stream after that.
///
/// When it empties an outbox that had refused a message, it tells the
/// state: `HostModes` refused then is owed to the client, and nothing else
/// would offer it again if the client and its panes have gone quiet.
async fn write_replies(
    client: ClientId,
    mut write: OwnedWriteHalf,
    mut outbox: OutboxReceiver,
    inbox: &mpsc::Sender<StateMsg>,
    written: watch::Sender<u64>,
) {
    let mut hung_up = false;
    while let Some(msg) = outbox.recv().await {
        if !hung_up && let Err(err) = write_message(&mut write, &msg).await {
            hung_up = is_hang_up(&err);
            if !hung_up {
                tracing::debug!(%client, %err, "write failed; closing the connection");
                return;
            }
            tracing::debug!(%client, %err, "hung up; reading what it had sent");
        }
        let settled = outbox.answers_settled();
        written.send_if_modified(|count| std::mem::replace(count, settled) != settled);
        // `try_send`: a full inbox means the state has messages to handle,
        // and it renders after each of them.
        if outbox.drained_after_refusal()
            && inbox.try_send(StateMsg::OutboxDrained { client }).is_err()
        {
            tracing::trace!(%client, "no wake-up sent for a drained outbox");
        }
    }
    tracing::debug!(%client, "dropped by the server; closing the connection");
}

/// Whether a write failed with `err` because the peer closed its end.
fn is_hang_up(err: &CodecError) -> bool {
    matches!(
        err,
        CodecError::Io(err)
            if matches!(err.kind(), io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset)
    )
}

#[cfg(test)]
mod tests {
    use flummux_config::ConfigSource;
    use flummux_protocol::{
        AgentRequest, DetachReason, PanesOf, ServerMessage, SplitAxis, client_handshake,
    };

    use tempfile::TempDir;
    use tokio::task::JoinHandle;

    use super::*;
    use crate::job::Runs;
    use crate::outbox::Delivery;

    /// The paths of a server whose sockets are in `dir`; nothing is made
    /// there.
    fn paths_in(dir: &TempDir) -> SocketPaths {
        flummux_protocol::resolve("s", Some(dir.path().as_os_str()), None, 0).expect("a valid name")
    }

    #[test]
    fn options_hold_the_configuration_the_loader_reads() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("config.toml");
        std::fs::write(&file, "[options]\nbase-index = 1\n").expect("write the config");
        let loader = ConfigLoader {
            source: Some(ConfigSource::Explicit(file)),
            home: Some("/h".into()),
            shell: Some("/bin/zsh".to_owned()),
            ..ConfigLoader::default()
        };
        let options = ServeOptions::load(paths_in(&dir), loader.clone()).expect("a valid file");
        assert_eq!(options.config, loader.load().expect("a valid file").config);
        assert_eq!(options.loader, loader);
    }

    #[test]
    fn a_bad_configuration_gives_no_options() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing = dir.path().join("missing.toml");
        let loader = ConfigLoader {
            source: Some(ConfigSource::Explicit(missing.clone())),
            ..ConfigLoader::default()
        };
        let err = ServeOptions::load(paths_in(&dir), loader).expect_err("no file");
        let named = format!("{}: cannot read: ", missing.display());
        assert!(err.to_string().starts_with(&named), "{err}");
    }

    /// Fills an outbox, offers it one more message (an answer to a counted
    /// request if `answer`), which it refuses, then has the writer write
    /// everything to a peer that reads it all. Returns the client, the
    /// state's inbox and the count of settled answers the writer publishes.
    async fn drain_a_full_outbox(
        answer: bool,
    ) -> (ClientId, mpsc::Receiver<StateMsg>, watch::Receiver<u64>) {
        let (server, mut peer) = UnixStream::pair().expect("socket pair");
        let (_read, write) = server.into_split();
        let (tx, outbox) = outbox::channel(OUTBOX);
        let (inbox, state_rx) = mpsc::channel(INBOX);
        let error = || ServerMessage::Error {
            message: "x".to_owned(),
        };
        for _ in 0..OUTBOX {
            assert_eq!(tx.send(error()), Delivery::Sent);
        }
        let refused = if answer {
            tx.send_answer(error())
        } else {
            tx.send(error())
        };
        assert_eq!(refused, Delivery::Full);
        let client = ClientId(3);
        let (written, settled) = watch::channel(0);
        tokio::spawn(async move {
            write_replies(client, write, outbox, &inbox, written).await;
        });
        for _ in 0..OUTBOX {
            read_message::<_, ServerMessage>(&mut peer)
                .await
                .expect("readable")
                .expect("message");
        }
        (client, state_rx, settled)
    }

    #[tokio::test]
    async fn draining_a_full_outbox_wakes_the_state() {
        let (client, mut state_rx, _settled) = drain_a_full_outbox(false).await;
        let woken = timeout(Duration::from_secs(10), state_rx.recv()).await;
        let msg = woken.expect("woken in time").expect("inbox open");
        assert!(matches!(msg, StateMsg::OutboxDrained { client: c } if c == client));
    }

    #[tokio::test]
    async fn an_answer_refused_by_a_full_outbox_still_frees_the_reader() {
        let (_client, _state_rx, mut settled) = drain_a_full_outbox(true).await;
        let freed = timeout(Duration::from_secs(10), settled.wait_for(|&n| n == 1)).await;
        assert!(
            freed.expect("in time").is_ok(),
            "the refused answer is settled"
        );
    }

    /// Sends `requests` from `peer`, then closes it.
    async fn send_and_hang_up(mut peer: UnixStream, requests: &[ClientMessage]) {
        for request in requests {
            write_message(&mut peer, request)
                .await
                .expect("write a request");
        }
    }

    /// A reader of a peer that has sent `requests` and hung up, the
    /// state's inbox it passes them to and the count of settled answers it
    /// waits on.
    async fn reading(
        requests: &[ClientMessage],
    ) -> (JoinHandle<()>, mpsc::Receiver<StateMsg>, watch::Sender<u64>) {
        let (server, peer) = UnixStream::pair().expect("socket pair");
        let (read, _write) = server.into_split();
        send_and_hang_up(peer, requests).await;
        let (inbox, state_rx) = mpsc::channel(INBOX);
        let (written, replies) = watch::channel(0);
        let reader = tokio::spawn(async move {
            read_requests(ClientId(3), read, &inbox, replies).await;
        });
        (reader, state_rx, written)
    }

    /// The request in `msg`, a forwarded one.
    fn forwarded(msg: Option<StateMsg>) -> ClientMessage {
        match msg {
            Some(StateMsg::ClientRequest { msg, .. }) => msg,
            other => panic!("expected a request, got {other:?}"),
        }
    }

    /// Checks that each of `requests` is read only once the answer to the
    /// one before is settled.
    async fn each_waits_for_the_last(requests: [ClientMessage; 3]) {
        let (reader, mut state_rx, written) = reading(&requests).await;
        assert_eq!(forwarded(state_rx.recv().await), requests[0]);
        written.send_modify(|count| *count += 1);
        assert_eq!(forwarded(state_rx.recv().await), requests[1]);
        // The writer ends with the second reply unwritten: the reader stops
        // without taking the third request.
        drop(written);
        reader.await.expect("the reader ends");
        assert!(state_rx.try_recv().is_err(), "the third request was read");
    }

    /// Agent request `id`, asking for `request`.
    fn agent(id: u64, request: AgentRequest) -> ClientMessage {
        ClientMessage::AgentRequest { id, request }
    }

    #[tokio::test]
    async fn a_command_waits_for_the_reply_to_the_one_before() {
        let command = |word: &str| ClientMessage::Command {
            args: vec![word.to_owned()],
            pane: None,
        };
        each_waits_for_the_last([command("first"), command("second"), command("third")]).await;
    }

    #[tokio::test]
    async fn an_agent_read_waits_for_the_reply_to_the_one_before() {
        let capture = AgentRequest::CapturePane {
            pane: None,
            start: None,
            end: None,
            styles: false,
        };
        let panes = AgentRequest::ListPanes {
            scope: PanesOf::All,
        };
        each_waits_for_the_last([
            agent(1, AgentRequest::ListSessions),
            agent(2, capture),
            agent(3, panes),
        ])
        .await;
    }

    #[tokio::test]
    async fn an_agent_action_a_wait_and_a_cancel_are_passed_on_at_once() {
        let split = AgentRequest::SplitPane {
            pane: None,
            axis: SplitAxis::LeftRight,
            command: None,
            cwd: None,
            focus: false,
        };
        let wait = AgentRequest::WaitPane {
            pane: None,
            pattern: None,
            quiet_ms: None,
            until_exit: false,
            timeout_ms: 1000,
            after: None,
        };
        let cancel = AgentRequest::Cancel { id: 1 };
        let requests = [agent(1, split), agent(2, wait), agent(3, cancel)];
        let (reader, mut state_rx, written) = reading(&requests).await;
        // The writer ends having written nothing: a reader waiting for an
        // answer would stop after the first request.
        drop(written);
        for request in &requests {
            assert_eq!(&forwarded(state_rx.recv().await), request);
        }
        reader.await.expect("the reader ends");
    }

    /// Runs the connection of a client that has shaken hands and sent nothing
    /// more. Returns the client's end, the state's inbox, which holds one
    /// message, so the reader cannot run ahead of the writer, and a channel
    /// that closes when the connection ends.
    async fn shaken_hands() -> (UnixStream, mpsc::Receiver<StateMsg>, mpsc::Receiver<()>) {
        let (server, mut client) = UnixStream::pair().expect("socket pair");
        let (inbox, state_rx) = mpsc::channel(1);
        let (wake, _) = mpsc::channel(1);
        let (live, ended) = mpsc::channel(1);
        let pending = Pending::default().enter(&wake);
        tokio::spawn(connection(ClientId(3), server, inbox, pending, live));
        client_handshake(&mut client).await.expect("handshake");
        (client, state_rx, ended)
    }

    /// The outbox and the process the next message registers a client with.
    async fn registration(
        state_rx: &mut mpsc::Receiver<StateMsg>,
    ) -> (outbox::OutboxSender, Option<Lineage>) {
        let Some(StateMsg::ClientConnected { tx, peer, .. }) = state_rx.recv().await else {
            panic!("expected the client's registration");
        };
        (tx, peer)
    }

    /// Runs the connection of a client that sends `requests` and hangs up at
    /// once, and has `offer` put a reply in its outbox before any of them
    /// has been read. Checks that the connection still passes every one on
    /// to the state, then the client's leaving, and ends.
    async fn all_are_passed_on_after_a_hang_up(
        requests: &[ClientMessage],
        offer: fn(&outbox::OutboxSender, ServerMessage) -> Delivery,
    ) {
        let (peer, mut state_rx, mut ended) = shaken_hands().await;
        send_and_hang_up(peer, requests).await;
        let (tx, _) = registration(&mut state_rx).await;
        let reply = ServerMessage::Error {
            message: "x".to_owned(),
        };
        assert_eq!(offer(&tx, reply), Delivery::Sent);
        let mut next = async || {
            timeout(Duration::from_secs(10), state_rx.recv())
                .await
                .expect("the reader goes on")
        };
        for request in requests {
            assert_eq!(&forwarded(next().await), request);
        }
        assert!(matches!(next().await, Some(StateMsg::ClientGone { .. })));
        assert!(ended.recv().await.is_none(), "the connection ends");
    }

    #[tokio::test]
    async fn a_connection_carries_its_peers_lineage() {
        let (_client, mut state_rx, _ended) = shaken_hands().await;
        let (_, peer) = registration(&mut state_rx).await;
        assert_eq!(peer.expect("identified").pids, [std::process::id()]);
    }

    /// Regression for #272. The first message is larger than the socket takes
    /// at once, so the key arrives while the farewell behind it is unwritten.
    #[tokio::test]
    async fn a_key_typed_as_the_state_stops_does_not_cost_the_client_its_farewell() {
        let (mut peer, mut state_rx, _ended) = shaken_hands().await;
        let (tx, _) = registration(&mut state_rx).await;
        drop(state_rx);
        let queued = [
            ServerMessage::SetClipboard {
                text: "x".repeat(4 << 20),
            },
            ServerMessage::Detached {
                reason: DetachReason::ServerExiting,
            },
        ];
        for msg in &queued {
            assert_eq!(tx.send(msg.clone()), Delivery::Sent);
        }
        drop(tx);
        let key = ClientMessage::Input(b"x".to_vec());
        write_message(&mut peer, &key).await.expect("type a key");
        for msg in queued {
            let read = timeout(Duration::from_secs(10), read_message(&mut peer)).await;
            assert_eq!(read.expect("in time").expect("readable"), Some(msg));
        }
    }

    #[tokio::test]
    async fn the_last_input_of_a_client_that_hung_up_outlives_a_failed_write() {
        let keys = [b"a", b"b", b"c", b"d"].map(|key| ClientMessage::Input(key.to_vec()));
        all_are_passed_on_after_a_hang_up(&keys, outbox::OutboxSender::send).await;
    }

    #[tokio::test]
    async fn an_answer_a_client_that_hung_up_never_gets_still_frees_the_reader() {
        let command = ClientMessage::Command {
            args: vec!["first".to_owned()],
            pane: None,
        };
        let requests = [command, ClientMessage::Input(b"a".to_vec())];
        all_are_passed_on_after_a_hang_up(&requests, outbox::OutboxSender::send_answer).await;
    }

    #[tokio::test(start_paused = true)]
    async fn shutdown_does_not_wait_once_every_pane_is_reaped() {
        let (pane, panes) = mpsc::channel::<()>(1);
        drop(pane);
        let start = Instant::now();
        assert!(ended_by(panes, start + SHUTDOWN_TIMEOUT).await);
        assert_eq!(start.elapsed(), Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn shutdown_stops_waiting_at_the_bound() {
        let (_stuck, panes) = mpsc::channel::<()>(1);
        let start = Instant::now();
        assert!(!ended_by(panes, start + SHUTDOWN_TIMEOUT).await);
        assert_eq!(start.elapsed(), SHUTDOWN_TIMEOUT);
    }

    /// A claim on a socket file being released after the runs, as a
    /// stopping server does, in a task started now with the shutdown bound.
    /// Gives the file's directory, its path, a run still going, the release
    /// and when it started.
    fn releasing() -> (TempDir, PathBuf, Runs, JoinHandle<()>, Instant) {
        let dir = tempfile::tempdir().expect("tempdir");
        let socket = dir.path().join("socket");
        File::create(&socket).expect("create the socket file");
        let lock = File::create(dir.path().join("lock")).expect("create the lock file");
        let claim = Claim {
            socket: socket.clone(),
            _lock: lock,
        };
        let (stop, run) = runs();
        let start = Instant::now();
        let deadline = start + SHUTDOWN_TIMEOUT;
        let release = tokio::spawn(release_after_status_runs(stop, claim, deadline));
        (dir, socket, run, release, start)
    }

    #[tokio::test(start_paused = true)]
    async fn the_name_is_released_only_once_the_status_runs_have_ended() {
        let (_dir, socket, run, mut release, _) = releasing();
        let waiting = timeout(Duration::from_secs(1), &mut release).await;
        assert!(waiting.is_err(), "the release waits for the run");
        assert!(socket.exists(), "the name is held while the run goes on");
        drop(run);
        release.await.expect("the release does not panic");
        assert!(!socket.exists());
    }

    #[tokio::test(start_paused = true)]
    async fn the_name_is_released_at_the_bound_if_a_status_run_never_ends() {
        let (_dir, socket, _stuck, release, start) = releasing();
        release.await.expect("the release does not panic");
        assert!(!socket.exists());
        assert_eq!(start.elapsed(), SHUTDOWN_TIMEOUT);
    }

    #[tokio::test]
    async fn connections_made_before_the_starter_left_are_counted_first() {
        let dir = tempfile::tempdir().expect("tempdir");
        let socket = dir.path().join("s");
        let listener = UnixListener::bind(&socket).expect("listen");
        let connect = |_| std::os::unix::net::UnixStream::connect(&socket).expect("connect");
        let _clients = [0; 3].map(connect);
        let (inbox, mut state_rx) = mpsc::channel(INBOX);
        let (live, _ended) = mpsc::channel(1);
        let pending = Pending::default();
        let told = async {
            let msg = state_rx.recv().await;
            assert!(matches!(msg, Some(StateMsg::StarterGone)), "{msg:?}");
            assert_eq!(pending.count(), 3);
        };
        // The message is looked at first: were `accept_loop` polled again before
        // it, connections accepted too late would be counted as well.
        tokio::select! {
            biased;
            told = timeout(Duration::from_secs(10), told) => told.expect("told in time"),
            () = accept_loop(&listener, inbox, &pending, &live, async {}) => {}
        }
    }

    #[tokio::test]
    async fn a_pipe_is_closed_once_its_other_end_is() {
        let (pipe, held) = io::pipe().expect("create a pipe");
        let closed = closed(pipe.into());
        tokio::pin!(closed);
        assert!(timeout(Duration::ZERO, &mut closed).await.is_err(), "held");
        drop(held);
        let ended = timeout(Duration::from_secs(10), closed).await;
        ended.expect("seen in time").expect("a pipe");
    }
}
