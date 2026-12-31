//! A server on a private temporary socket, and a client that speaks the wire
//! protocol and keeps a copy of the screen it is sent.

use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::Duration;

use flummux_config::{Config, ConfigSource, Options};
use flummux_protocol::{
    Cell, CellWidth, ClientEnvironment, ClientMessage, FrameUpdate, HostTerminal, MouseReport,
    NewSession, ServerMessage, Size, SocketPaths, client_handshake, read_message, resolve,
    write_message,
};
use flummux_server::{ConfigLoader, ServeError, ServeOptions, ServeOutcome, ServerConfig, serve};
use tempfile::TempDir;
use tokio::io::AsyncWriteExt;
use tokio::net::UnixStream;
use tokio::task::JoinHandle;
use tokio::time::timeout;

/// Only a guard against hangs: every wait ends on a condition.
pub(crate) const GUARD: Duration = Duration::from_secs(10);
/// The terminal size every test client reports.
pub(crate) const SIZE: Size = Size { cols: 80, rows: 24 };
/// The terminal every test client attaches.
const TERMINAL: HostTerminal = HostTerminal {
    size: SIZE,
    erase: flummux_pty::ERASE,
};
/// Unix socket paths are limited to about 104 bytes on macOS.
const MAX_SOCKET_PATH: usize = 100;

/// Socket paths inside a fresh private temporary directory.
pub(crate) fn temp_paths() -> (TempDir, SocketPaths) {
    // Under /tmp with a short prefix: macOS's per-user `$TMPDIR` is long
    // enough to push the socket path towards the limit.
    let dir = tempfile::Builder::new()
        .prefix("fx")
        .tempdir_in("/tmp")
        .expect("create a temporary directory");
    let uid = std::fs::metadata(dir.path()).expect("stat tempdir").uid();
    let paths = resolve("t", None, Some(dir.path().as_os_str()), uid).expect("valid name");
    let len = paths.socket.as_os_str().len();
    assert!(len < MAX_SOCKET_PATH, "socket path too long: {len} bytes");
    (dir, paths)
}

/// What loads the configuration at `source`: panes default to `/bin/sh`.
fn loader(source: Option<ConfigSource>) -> ConfigLoader {
    ConfigLoader {
        source,
        home: None,
        shell: Some("/bin/sh".to_owned()),
        ..ConfigLoader::default()
    }
}

/// The options every test server runs with: panes default to `/bin/sh`.
pub(crate) fn options(paths: &SocketPaths) -> ServeOptions {
    options_with(paths, |_| ())
}

/// Like [`options`], with the `[options]` table changed by `edit` first.
pub(crate) fn options_with(paths: &SocketPaths, edit: impl FnOnce(&mut Options)) -> ServeOptions {
    let mut config = Config::default();
    edit(&mut config.options);
    ServeOptions {
        paths: paths.clone(),
        config: ServerConfig::resolve(&config, Some("/bin/sh")).expect("valid test options"),
        loader: loader(None),
        starter_on_stdin: false,
    }
}

/// A `serve()` call running in the background.
pub(crate) struct TestServer {
    /// Where it listens.
    pub(crate) paths: SocketPaths,
    /// The running `serve()`.
    pub(crate) task: JoinHandle<Result<ServeOutcome, ServeError>>,
    _dir: TempDir,
}

impl TestServer {
    /// Starts a server in a new temporary directory.
    pub(crate) fn start() -> TestServer {
        TestServer::start_with(|_| ())
    }

    /// Starts a server in a new temporary directory, with the `[options]`
    /// table changed by `edit`.
    pub(crate) fn start_with(edit: impl FnOnce(&mut Options)) -> TestServer {
        let (dir, paths) = temp_paths();
        let opts = options_with(&paths, edit);
        TestServer::start_options(dir, paths, opts)
    }

    /// Starts a server on `paths`, which live in `dir`.
    pub(crate) fn start_in(dir: TempDir, paths: SocketPaths) -> TestServer {
        let opts = options(&paths);
        TestServer::start_options(dir, paths, opts)
    }

    /// Starts a server on `paths` (in `dir`) that read its configuration from
    /// `file`, which `source-file` reads again.
    pub(crate) fn start_from_file(dir: TempDir, paths: SocketPaths, file: &Path) -> TestServer {
        let source = ConfigSource::Explicit(file.to_path_buf());
        let opts =
            ServeOptions::load(paths.clone(), loader(Some(source))).expect("valid test file");
        TestServer::start_options(dir, paths, opts)
    }

    fn start_options(dir: TempDir, paths: SocketPaths, opts: ServeOptions) -> TestServer {
        let task = tokio::spawn(serve(opts));
        TestServer {
            paths,
            task,
            _dir: dir,
        }
    }

    /// Waits for `serve()` to return on its own.
    pub(crate) async fn finished(self) -> ServeOutcome {
        let joined = timeout(GUARD, self.task).await.expect("serve returns");
        joined.expect("no panic").expect("serve succeeds")
    }
}

/// Connects to `paths.socket` without a handshake, retrying until the server
/// has bound it (the server starts in the background).
pub(crate) async fn connect_raw(paths: &SocketPaths) -> UnixStream {
    let attempt = async {
        loop {
            match UnixStream::connect(&paths.socket).await {
                Ok(stream) => return stream,
                // Not bound yet, or still the stale file the server replaces.
                Err(_) => tokio::task::yield_now().await,
            }
        }
    };
    timeout(GUARD, attempt).await.expect("server accepts")
}

/// The next message from `stream`, or `None` at a clean end of stream.
pub(crate) async fn next_message(stream: &mut UnixStream) -> Option<ServerMessage> {
    let msg = timeout(GUARD, read_message(stream)).await;
    msg.expect("message in time").expect("well-formed message")
}

/// A command that runs `script` in a shell with no startup files.
pub(crate) fn sh(script: &str) -> Vec<String> {
    vec!["/bin/sh".into(), "-c".into(), script.into()]
}

/// What a client has drawn from the frames it was sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FrameState {
    /// The grid size.
    pub(crate) size: Size,
    /// Row-major cells.
    pub(crate) cells: Vec<Cell>,
}

impl FrameState {
    fn new(size: Size) -> FrameState {
        FrameState {
            size,
            cells: vec![Cell::blank(); size.area()],
        }
    }

    /// Applies a full frame or a diff.
    pub(crate) fn apply(&mut self, update: &FrameUpdate) {
        if update.full || update.size != self.size {
            *self = FrameState::new(update.size);
        }
        let cols = usize::from(self.size.cols);
        for run in &update.runs {
            let start = usize::from(run.row) * cols + usize::from(run.col);
            for (offset, cell) in run.cells.iter().enumerate() {
                if let Some(slot) = self.cells.get_mut(start + offset) {
                    *slot = cell.clone();
                }
            }
        }
    }

    /// The character at `row`, `col`, or a space outside the grid.
    pub(crate) fn char_at(&self, row: u16, col: u16) -> char {
        if row >= self.size.rows || col >= self.size.cols {
            return ' ';
        }
        let index = usize::from(row) * usize::from(self.size.cols) + usize::from(col);
        self.cells.get(index).map_or(' ', |cell| cell.ch)
    }

    /// The characters of column `col`, top to bottom.
    pub(crate) fn column(&self, col: u16) -> String {
        (0..self.size.rows)
            .map(|row| self.char_at(row, col))
            .collect()
    }

    /// The visible text, one line per row.
    pub(crate) fn text(&self) -> String {
        let cols = usize::from(self.size.cols).max(1);
        let rows = self.cells.chunks(cols).map(|row| {
            row.iter()
                .filter(|c| c.width != CellWidth::WideSpacer)
                .map(|c| c.ch)
                .collect::<String>()
        });
        rows.collect::<Vec<_>>().join("\n")
    }
}

/// A connected client that has completed the handshake.
pub(crate) struct TestClient {
    stream: UnixStream,
    screen: FrameState,
}

impl TestClient {
    /// Connects and does the handshake.
    pub(crate) async fn connect(paths: &SocketPaths) -> TestClient {
        TestClient::handshake(connect_raw(paths).await).await
    }

    /// Does the handshake on a connection made earlier with [`connect_raw`].
    pub(crate) async fn handshake(mut stream: UnixStream) -> TestClient {
        let shaken = timeout(GUARD, client_handshake(&mut stream)).await;
        shaken
            .expect("handshake in time")
            .expect("handshake succeeds");
        TestClient {
            stream,
            screen: FrameState::new(SIZE),
        }
    }

    /// Connects and creates an attached session running `command`.
    pub(crate) async fn create(paths: &SocketPaths, command: Vec<String>) -> TestClient {
        TestClient::create_on(TestClient::connect(paths).await, command).await
    }

    /// Creates an attached session running `command`.
    pub(crate) async fn create_on(mut client: TestClient, command: Vec<String>) -> TestClient {
        let msg = ClientMessage::NewSession(NewSession {
            command: Some(command),
            attach: Some(TERMINAL),
            ..NewSession::default()
        });
        client.send(&msg).await;
        client.expect_attached().await;
        client
    }

    /// Connects and attaches to the most recent session.
    pub(crate) async fn attach(paths: &SocketPaths) -> TestClient {
        let mut client = TestClient::connect(paths).await;
        let msg = ClientMessage::AttachSession {
            target: None,
            terminal: TERMINAL,
            environment: ClientEnvironment::default(),
        };
        client.send(&msg).await;
        client.expect_attached().await;
        client
    }

    /// Sends one message.
    pub(crate) async fn send(&mut self, msg: &ClientMessage) {
        let sent = timeout(GUARD, write_message(&mut self.stream, msg)).await;
        sent.expect("send in time").expect("send succeeds");
    }

    /// The next message; the connection must still be open.
    pub(crate) async fn recv(&mut self) -> ServerMessage {
        next_message(&mut self.stream)
            .await
            .expect("connection open")
    }

    /// Checks the server confirms the attachment, then tells the terminal
    /// which modes to report.
    async fn expect_attached(&mut self) {
        self.expect(ServerMessage::Attached { name: "0".into() })
            .await;
        self.expect(ServerMessage::HostModes {
            mouse: MouseReport::Off,
            focus_events: false,
        })
        .await;
    }

    /// Skips frames, then checks the next message is `want`.
    pub(crate) async fn expect(&mut self, want: ServerMessage) {
        loop {
            match self.recv().await {
                ServerMessage::Frame(update) => self.screen.apply(&update),
                other => return assert_eq!(other, want),
            }
        }
    }

    /// Applies frames until `done` holds for the screen.
    pub(crate) async fn wait_until(&mut self, done: impl Fn(&FrameState) -> bool) -> FrameState {
        while !done(&self.screen) {
            match self.recv().await {
                ServerMessage::Frame(update) => self.screen.apply(&update),
                other => panic!("waiting for the screen, got {other:?}"),
            }
        }
        self.screen.clone()
    }

    /// Applies frames until `text` is on screen.
    pub(crate) async fn wait_for_text(&mut self, text: &str) -> FrameState {
        self.wait_until(|screen| screen.text().contains(text)).await
    }

    /// Applies frames until a full one has been applied, skipping the host
    /// modes a reload sends.
    pub(crate) async fn wait_for_redraw(&mut self) {
        loop {
            match self.recv().await {
                ServerMessage::Frame(update) => {
                    self.screen.apply(&update);
                    if update.full {
                        return;
                    }
                }
                ServerMessage::HostModes { .. } => {}
                other => panic!("waiting for a redraw, got {other:?}"),
            }
        }
    }

    /// The next frame, which must be a full one, applied.
    pub(crate) async fn full_frame(&mut self) -> FrameState {
        match self.recv().await {
            ServerMessage::Frame(update) if update.full => self.screen.apply(&update),
            other => panic!("expected a full frame, got {other:?}"),
        }
        self.screen.clone()
    }

    /// Closes the connection cleanly.
    pub(crate) async fn close(mut self) {
        let shut = timeout(GUARD, self.stream.shutdown()).await;
        shut.expect("shutdown in time").expect("shutdown succeeds");
    }
}
