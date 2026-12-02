//! The server's front door: single-instance locking, the Unix socket, and a
//! task per connection that feeds the state actor.

use std::fs::{File, OpenOptions, Permissions};
use std::io;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use flummux_config::ConfigSource;
use flummux_protocol::{
    ClientMessage, HandshakeError, ServerMessage, SocketError, SocketPaths, ensure_private_dir,
    read_message, server_handshake, write_message,
};
use rustix::fs::{FlockOperation, flock};
use rustix::io::Errno;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{UnixListener, UnixStream};
use tokio::signal::unix::{Signal, SignalKind, signal};
use tokio::sync::{mpsc, watch};
use tokio::time::timeout;

use crate::event_loop::{
    INBOX, OUTBOX, Pending, PendingGuard, StateMsg, pty_state, run_state, tick_while_animating,
};
use crate::model::ClientId;
use crate::settings::ServerConfig;
use crate::state::ReloadEnv;

/// How long a new connection has to say `Hello`. Only a guard so a silent
/// connection cannot hold a task and a descriptor forever.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
/// How long to pause after a failed `accept`.
const ACCEPT_BACKOFF: Duration = Duration::from_millis(100);
/// How long a finished server waits for connections to write their last
/// messages. Bounded so a stuck peer cannot keep a dead server alive.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(2);

/// How to run a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServeOptions {
    /// Where the socket, lock and log files live.
    pub paths: SocketPaths,
    /// The resolved configuration.
    pub config: ServerConfig,
    /// The file `config` came from, which `source-file` without a path
    /// reads again; `None` when it did not come from a file.
    pub config_source: Option<ConfigSource>,
    /// The home directory, which `~/` in a `source-file` path stands for.
    pub home: Option<PathBuf>,
    /// `$SHELL`, which `default-shell` falls back to when a reload resolves
    /// the configuration.
    pub shell: Option<String>,
}

impl ServeOptions {
    /// Options for a server at `paths` with the built-in configuration, whose
    /// panes run `$SHELL` (or `/bin/sh`). `$HOME` and `$SHELL` are read here,
    /// once.
    pub fn new(paths: SocketPaths) -> Self {
        let shell = std::env::var("SHELL").ok();
        ServeOptions {
            paths,
            config: ServerConfig::defaults(shell.as_deref()),
            config_source: None,
            home: std::env::var_os("HOME").map(PathBuf::from),
            shell,
        }
    }
}

/// How [`serve`] ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServeOutcome {
    /// The server ran until it had nothing left, or was told to stop.
    Finished,
    /// Another server holds the lock for these paths; nothing was changed.
    AlreadyRunning,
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

/// Runs a server on `opts.paths` until no sessions or clients remain, or
/// until SIGTERM or SIGINT. SIGHUP is ignored.
///
/// Only one server runs per set of paths: the lock file decides which, and
/// only its holder touches the socket.
///
/// # Errors
///
/// [`ServeError`] if the directory is unsafe or the lock or socket cannot be
/// set up. Nothing a client or pane does makes this fail.
pub async fn serve(opts: ServeOptions) -> Result<ServeOutcome, ServeError> {
    let ServeOptions {
        paths,
        config,
        config_source,
        home,
        shell,
    } = opts;
    ensure_private_dir(&paths.dir, rustix::process::getuid().as_raw())?;
    let Some(lock) = take_lock(&paths.lock)? else {
        tracing::info!(socket = %paths.socket.display(), "a server is already running");
        return Ok(ServeOutcome::AlreadyRunning);
    };
    let handlers = SignalHandlers::install();
    let (listener, claim) = listen(&paths.socket, lock)?;
    tracing::info!(socket = %paths.socket.display(), "listening");
    let (inbox, rx) = mpsc::channel(INBOX);
    let env = pane_env(&paths.socket);
    for warning in config.warnings() {
        tracing::warn!("{warning}");
    }
    let reload = ReloadEnv {
        source: config_source,
        home,
        shell,
    };
    let state = pty_state(config, env, reload, &inbox);
    let signals = tokio::spawn(forward_signals(handlers, inbox.clone()));
    let (animating, animating_rx) = watch::channel(false);
    tokio::spawn(tick_while_animating(inbox.clone(), animating_rx));
    let pending = Pending::default();
    let (live, drained) = mpsc::channel(1);
    tokio::select! {
        () = run_state(state, rx, pending.clone(), animating, inbox.downgrade()) => {}
        () = accept_loop(&listener, inbox, &pending, &live) => {}
    }
    signals.abort();
    // Stop accepting before the socket goes, then let the lock go last.
    drop(listener);
    drop(claim);
    drain(live, drained).await;
    tracing::info!("server finished");
    Ok(ServeOutcome::Finished)
}

/// Waits, for a bounded time, until every connection task has ended.
///
/// The state's last act on shutdown is queueing a farewell for each client;
/// the connection tasks write it. Returning before they have would let the
/// runtime drop them first, and clients would see a lost server instead of
/// the server exiting.
async fn drain(live: mpsc::Sender<()>, mut drained: mpsc::Receiver<()>) {
    // Only the connections' clones may keep the channel open.
    drop(live);
    // Nothing is ever sent: the receiver sees the end once every sender is
    // gone, which is when the last connection task finishes.
    if timeout(DRAIN_TIMEOUT, drained.recv()).await.is_err() {
        tracing::warn!("connections still open after the shutdown grace period");
    }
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
    let flummux = format!("{},{}", socket.display(), std::process::id());
    vec![("FLUMMUX".to_owned(), flummux)]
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
async fn accept_loop(
    listener: &UnixListener,
    inbox: mpsc::Sender<StateMsg>,
    pending: &Pending,
    live: &mpsc::Sender<()>,
) {
    let mut next = 0;
    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                let client = ClientId(next);
                next += 1;
                let guard = pending.enter(&inbox);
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
}

/// Runs one connection: the handshake, then requests in and replies out
/// until either side stops. Only a client that completes the handshake is
/// registered with the state. `pending` is released once registration is in
/// the inbox, or on any early return. `_live` is only held, so that
/// [`serve`] can tell when the task has ended.
async fn connection(
    client: ClientId,
    mut stream: UnixStream,
    inbox: mpsc::Sender<StateMsg>,
    pending: PendingGuard,
    _live: mpsc::Sender<()>,
) {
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
    let (tx, outbox) = mpsc::channel(OUTBOX);
    if inbox
        .send(StateMsg::ClientConnected { client, tx })
        .await
        .is_err()
    {
        return;
    }
    drop(pending);
    tracing::debug!(%client, "connected");
    let (read, write) = stream.into_split();
    // Whichever direction ends first ends the connection: the other half is
    // dropped with it, which closes the socket.
    tokio::select! {
        () = read_requests(client, read, &inbox) => {}
        () = write_replies(client, write, outbox, &inbox) => {}
    }
    if inbox.send(StateMsg::ClientGone { client }).await.is_err() {
        tracing::debug!(%client, "state already stopped");
    }
}

/// Passes requests to the state until the client leaves or sends something
/// unreadable.
async fn read_requests(client: ClientId, mut read: OwnedReadHalf, inbox: &mpsc::Sender<StateMsg>) {
    loop {
        match read_message::<_, ClientMessage>(&mut read).await {
            Ok(Some(msg)) => {
                if inbox
                    .send(StateMsg::ClientRequest { client, msg })
                    .await
                    .is_err()
                {
                    return;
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

/// Writes the client's outbox to it. Ends when the state drops the outbox,
/// after everything already queued has been written, or when a write fails.
///
/// When it empties an outbox that was full, it tells the state: frames
/// offered to a full outbox were dropped, and the state owes the client a
/// redraw that nothing else would trigger if the pane has gone quiet.
async fn write_replies(
    client: ClientId,
    mut write: OwnedWriteHalf,
    mut outbox: mpsc::Receiver<ServerMessage>,
    inbox: &mpsc::Sender<StateMsg>,
) {
    let mut was_full = false;
    while let Some(msg) = outbox.recv().await {
        // The state can only add to the queue, so a queue that was full when
        // it offered a frame still holds all but the message just taken.
        was_full |= outbox.len() + 1 >= OUTBOX;
        if let Err(err) = write_message(&mut write, &msg).await {
            tracing::debug!(%client, %err, "write failed; closing the connection");
            return;
        }
        if was_full && outbox.is_empty() {
            was_full = false;
            // `try_send`: a full inbox means the state has messages to handle,
            // and it renders after each of them.
            if inbox.try_send(StateMsg::OutboxDrained { client }).is_err() {
                tracing::trace!(%client, "no wake-up sent for a drained outbox");
            }
        }
    }
    tracing::debug!(%client, "dropped by the server; closing the connection");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn draining_a_full_outbox_wakes_the_state() {
        let (server, mut peer) = UnixStream::pair().expect("socket pair");
        let (_read, write) = server.into_split();
        let (tx, outbox) = mpsc::channel(OUTBOX);
        let (inbox, mut state_rx) = mpsc::channel(INBOX);
        for _ in 0..OUTBOX {
            let message = "x".to_owned();
            tx.try_send(ServerMessage::Error { message })
                .expect("outbox has room");
        }
        let client = ClientId(3);
        tokio::spawn(async move { write_replies(client, write, outbox, &inbox).await });
        for _ in 0..OUTBOX {
            read_message::<_, ServerMessage>(&mut peer)
                .await
                .expect("readable")
                .expect("message");
        }
        let woken = timeout(Duration::from_secs(10), state_rx.recv()).await;
        let msg = woken.expect("woken in time").expect("inbox open");
        assert!(matches!(msg, StateMsg::OutboxDrained { client: c } if c == client));
    }
}
