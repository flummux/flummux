//! Test doubles shared by the state and event loop tests.

use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LockResult, Mutex, MutexGuard, OnceLock};

use flummux_config::{
    BindingSpec, COPY_MODE_TABLE, COPY_MODE_VI_TABLE, Config, MessageType, Origin, Status, Table,
};
use flummux_protocol::{ClientEnvironment, NotificationSequence, ServerMessage, Size};
use flummux_pty::PtyError;
use tokio::sync::watch;

use crate::bindings::KeyTable;
pub(crate) use crate::clock::ManualClock;
use crate::event_loop::StateMsg;
use crate::format::Reading;
use crate::job::JobStart;
use crate::model::{ClientId, PaneId};
use crate::outbox::OutboxSender;
use crate::peer::Lineage;
use crate::pty::input::Drain;
use crate::pty::{PaneSpawner, PaneStart, ProcessProbe, SpawnError, SpawnSpec};
use crate::render::Grid;
use crate::settings::{ConfigLoader, LoadError, LoadedConfig, ServerConfig, SettingsError};
use crate::state::{Effect, Limits, State};

/// Every spawn the fake was asked for, in order.
pub(crate) type Spawned = Arc<Mutex<Vec<(PaneId, SpawnSpec, Size)>>>;
/// The writer's end of every pane the fake started.
pub(crate) type Receivers = Arc<Mutex<HashMap<PaneId, FakePane>>>;

/// What the state sent a fake pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PaneRequest {
    /// Bytes typed into the pane.
    Write(Vec<u8>),
    /// The pane's new terminal size.
    Resize(Size),
}

/// The writer's end of a fake pane: its queued input and its size, which the
/// test reads in place of a writer task.
#[derive(Debug)]
pub(crate) struct FakePane {
    input: Drain,
    size: watch::Receiver<Size>,
}

impl FakePane {
    /// The writes queued since the last look, in order, then the newest size
    /// if one was sent since the last look.
    pub(crate) fn take(&mut self) -> Vec<PaneRequest> {
        let mut requests: Vec<PaneRequest> = std::iter::from_fn(|| self.input.try_recv())
            .map(PaneRequest::Write)
            .collect();
        let size = self.size.borrow_and_update();
        if size.has_changed() {
            requests.push(PaneRequest::Resize(*size));
        }
        requests
    }

    /// Every byte written since the last look, in order, as one run; a
    /// resize is left out.
    pub(crate) fn take_written(&mut self) -> Vec<u8> {
        self.take()
            .into_iter()
            .filter_map(|request| match request {
                PaneRequest::Write(bytes) => Some(bytes),
                PaneRequest::Resize(_) => None,
            })
            .flatten()
            .collect()
    }

    /// The next write, waiting for one; `None` once the pane's handle is
    /// gone, which frees whatever was still queued.
    pub(crate) async fn next_write(&mut self) -> Option<Vec<u8>> {
        self.input.recv().await
    }

    /// Whether the pane's handle is gone, which closes the terminal of a
    /// real pane.
    pub(crate) fn let_go(&self) -> bool {
        self.size.has_changed().is_err()
    }
}

/// What every fake pane reports as its foreground process, that process's
/// directory and its process group, which the test may change at any time,
/// and how many times a pane was asked for each.
#[derive(Debug, Clone, Default)]
pub(crate) struct Foreground {
    name: Arc<Mutex<Option<String>>>,
    lookups: Arc<AtomicUsize>,
    directory: Arc<Mutex<Option<String>>>,
    directory_lookups: Arc<AtomicUsize>,
    group: Arc<Mutex<Option<u32>>>,
    group_lookups: Arc<AtomicUsize>,
    alive: Arc<Mutex<Option<u32>>>,
}

impl Foreground {
    /// The name every pane reports, to read or change.
    pub(crate) fn lock(&self) -> LockResult<MutexGuard<'_, Option<String>>> {
        self.name.lock()
    }

    /// How many times any pane has been asked for its foreground process.
    pub(crate) fn lookups(&self) -> usize {
        self.lookups.load(Ordering::Relaxed)
    }

    /// Has every pane report `directory` as its foreground process's
    /// directory. Until then none can be read.
    pub(crate) fn set_directory(&self, directory: &str) {
        *self.directory.lock().unwrap() = Some(directory.to_owned());
    }

    /// How many times any pane has been asked for its foreground process's
    /// directory.
    pub(crate) fn directory_lookups(&self) -> usize {
        self.directory_lookups.load(Ordering::Relaxed)
    }

    /// Has every pane report `group` as its foreground process group.
    pub(crate) fn set_group(&self, group: Option<u32>) {
        *self.group.lock().unwrap() = group;
    }

    /// Has `group` be the one process group that exists, or none: every
    /// other group is gone.
    pub(crate) fn set_alive(&self, group: Option<u32>) {
        *self.alive.lock().unwrap() = group;
    }

    /// How many times any pane has been asked for its foreground process
    /// group.
    pub(crate) fn group_lookups(&self) -> usize {
        self.group_lookups.load(Ordering::Relaxed)
    }
}

/// The process id of the first fake pane, `%0`.
const FIXED_PID: u32 = 4242;

/// The process id the fake pane `pane` reports once it has started.
pub(crate) const fn fixed_pid(pane: PaneId) -> u32 {
    FIXED_PID + pane.0
}

/// A probe that reports the name, directory, group and living group its
/// test last set, and the [`fixed_pid`] of its pane.
#[derive(Debug)]
struct FixedProbe {
    foreground: Foreground,
    pane: PaneId,
}

impl ProcessProbe for FixedProbe {
    fn command(&self) -> Option<String> {
        self.foreground.lookups.fetch_add(1, Ordering::Relaxed);
        self.foreground.lock().unwrap().clone()
    }

    fn directory(&self) -> Option<String> {
        self.foreground
            .directory_lookups
            .fetch_add(1, Ordering::Relaxed);
        self.foreground.directory.lock().unwrap().clone()
    }

    fn group(&self) -> Option<u32> {
        self.foreground
            .group_lookups
            .fetch_add(1, Ordering::Relaxed);
        *self.foreground.group.lock().unwrap()
    }

    fn group_exists(&self, group: u32) -> bool {
        *self.foreground.alive.lock().unwrap() == Some(group)
    }

    fn pid(&self) -> Option<u32> {
        Some(fixed_pid(self.pane))
    }
}

/// The process of a person's client in no pane: no child of the server.
pub(crate) fn outsider() -> Lineage {
    Lineage {
        pids: vec![9001],
        session: Some(9001),
        child: None,
        root: None,
    }
}

/// The registration of `client`, whose process is an [`outsider`].
pub(crate) fn connected(client: ClientId, tx: OutboxSender) -> StateMsg {
    StateMsg::ClientConnected {
        client,
        tx,
        peer: Some(outsider()),
    }
}

/// The error a start the test failed reports.
pub(crate) fn cannot_start() -> SpawnError {
    SpawnError::Pty(PtyError::Spawn(io::ErrorKind::NotFound.into()))
}

/// What the fake does with the next spawn it is asked for.
#[derive(Debug)]
enum NextSpawn {
    /// Waits until the test sends on, or drops, the paired sender.
    Hold(std::sync::mpsc::Receiver<()>),
    /// Fails with [`cannot_start`] and records nothing.
    Fail,
}

/// How a test steers the fake spawner, and learns what it has done.
#[derive(Clone, Default)]
pub(crate) struct SpawnControl {
    /// What the next spawn does, if not the usual.
    next: Arc<Mutex<Option<NextSpawn>>>,
    /// How many spawns the fake has recorded.
    recorded: watch::Sender<usize>,
}

impl SpawnControl {
    /// Holds the next spawn until the returned sender sends or drops.
    pub(crate) fn hold_next(&self) -> std::sync::mpsc::Sender<()> {
        let (release, held) = std::sync::mpsc::channel();
        *self.next.lock().unwrap() = Some(NextSpawn::Hold(held));
        release
    }

    /// Fails the next spawn with [`cannot_start`].
    pub(crate) fn fail_next(&self) {
        *self.next.lock().unwrap() = Some(NextSpawn::Fail);
    }

    /// Waits until the fake has recorded at least `n` spawns.
    pub(crate) async fn recorded(&self, n: usize) {
        let mut count = self.recorded.subscribe();
        count
            .wait_for(|&count| count >= n)
            .await
            .expect("the control holds the sender");
    }
}

/// Records spawns and keeps each pane's writer end for the test.
struct FakeSpawner {
    foreground: Foreground,
    spawned: Spawned,
    receivers: Receivers,
    control: SpawnControl,
}

impl PaneSpawner for FakeSpawner {
    fn spawn(&self, start: PaneStart) -> Result<Box<dyn ProcessProbe>, SpawnError> {
        let next = self.control.next.lock().unwrap().take();
        match next {
            Some(NextSpawn::Fail) => return Err(cannot_start()),
            Some(NextSpawn::Hold(held)) => {
                // An error means the test dropped the sender: released too.
                held.recv().ok();
            }
            None => {}
        }
        let (pane, spec, size, io) = start.open()?;
        self.spawned.lock().unwrap().push((pane, spec, size));
        let fake = FakePane {
            input: io.input,
            size: io.sizes,
        };
        self.receivers.lock().unwrap().insert(pane, fake);
        self.control.recorded.send_modify(|count| *count += 1);
        Ok(Box::new(FixedProbe {
            foreground: self.foreground.clone(),
            pane,
        }))
    }
}

/// What a client sends that has an SSH agent at `path` and none of the other
/// variables a session takes.
pub(crate) fn agent_socket(path: &str) -> ClientEnvironment {
    ClientEnvironment::read(|name| (name == "SSH_AUTH_SOCK").then(|| path.into()))
}

/// The built-in configuration with `/bin/sh` as the shell and the status
/// bar off, so that a client's window is its whole terminal.
pub(crate) fn test_config() -> ServerConfig {
    let mut config = Config::default();
    config.options.status = Status::Off;
    ServerConfig::resolve(&config, Some("/bin/sh")).expect("the test config is valid")
}

/// [`test_config`] with messages shown as a line.
pub(crate) fn line_config() -> ServerConfig {
    let mut config = test_config();
    config.message.kind = MessageType::Line;
    config
}

/// A state run by `config` whose panes are fakes with input backlogs that
/// hold `backlog_bytes` bytes of typed input, and the clock the state reads.
pub(crate) fn fake_state(
    config: ServerConfig,
    backlog_bytes: usize,
) -> (State, Spawned, Receivers, ManualClock) {
    fake_state_running(config, backlog_bytes, Foreground::default())
}

/// Like [`fake_state`], with every pane's foreground process named by
/// `foreground`.
pub(crate) fn fake_state_running(
    config: ServerConfig,
    backlog_bytes: usize,
    foreground: Foreground,
) -> (State, Spawned, Receivers, ManualClock) {
    let control = SpawnControl::default();
    fake_state_controlled(config, backlog_bytes, foreground, control)
}

/// Like [`fake_state_running`], with the fake's spawns steered by `control`.
pub(crate) fn fake_state_controlled(
    config: ServerConfig,
    backlog_bytes: usize,
    foreground: Foreground,
    control: SpawnControl,
) -> (State, Spawned, Receivers, ManualClock) {
    let spawned = Spawned::default();
    let receivers = Receivers::default();
    let fake = FakeSpawner {
        foreground,
        spawned: Arc::clone(&spawned),
        receivers: Arc::clone(&receivers),
        control,
    };
    let env = vec![("FLUMMUX".to_owned(), "sock,1".to_owned())];
    let clock = ManualClock::default();
    let state = State::new(
        config,
        Arc::new(fake),
        env,
        Box::new(clock.clone()),
        ConfigLoader::default(),
    )
    .with_limits(Limits {
        input_backlog: backlog_bytes,
        ..Limits::default()
    });
    (state, spawned, receivers, clock)
}

/// The configuration `toml` describes, resolved with `/bin/sh` as the shell.
pub(crate) fn config_from(toml: &str) -> ServerConfig {
    let config = flummux_config::parse(toml).expect("valid test configuration");
    ServerConfig::resolve(&config, Some("/bin/sh")).expect("resolvable test configuration")
}

/// `config` as if read from `/path/config.toml`.
pub(crate) fn loaded_config(config: ServerConfig) -> LoadedConfig {
    LoadedConfig {
        config,
        file: Some("/path/config.toml".into()),
    }
}

/// A reload failure for the file at `path`.
pub(crate) fn load_error(path: &str) -> LoadError {
    LoadError::Settings {
        path: path.into(),
        error: SettingsError::option("prefix", "bad"),
    }
}

/// A key table under `prefix` and `prefix2` with the default bindings and the
/// user's `extra` entries, `(table, key, command, repeat)`, over them. The
/// tables the entries name beyond the prefix and root tables are declared.
pub(crate) fn key_table(
    prefix: &str,
    prefix2: &str,
    escape_time_ms: u32,
    extra: &[(Table, &str, &str, bool)],
) -> KeyTable {
    let mut config = Config::default();
    config.options.prefix = prefix.into();
    config.options.prefix2 = prefix2.into();
    config.options.escape_time = escape_time_ms;
    let mut specs = config.bindings().expect("the defaults flatten");
    let mut tables: Vec<String> = Vec::new();
    for (table, key, command, repeat) in extra {
        let key = key.to_string();
        let origin = match table {
            Table::Prefix => Origin::Binding { key: key.clone() },
            Table::Root => Origin::RootBinding { key: key.clone() },
            Table::CopyMode | Table::CopyModeVi => Origin::KeyTable {
                table: if *table == Table::CopyMode {
                    COPY_MODE_TABLE.into()
                } else {
                    COPY_MODE_VI_TABLE.into()
                },
                key: key.clone(),
            },
            Table::Named(name) => {
                if !tables.contains(name) {
                    tables.push(name.clone());
                }
                Origin::KeyTable {
                    table: name.clone(),
                    key: key.clone(),
                }
            }
        };
        specs.push(BindingSpec {
            table: table.clone(),
            key,
            command: Some((*command).into()),
            repeat: *repeat,
            origin,
        });
    }
    KeyTable::from_specs(&config.options, &tables, &specs, &mut Reading::default())
        .expect("valid configuration")
}

/// A dispatcher that is current on no thread, kept so that a capture's own is
/// never the only one. While there is just one, `tracing` asks the thread that
/// logs an event first whether anyone wants it, and keeps the answer: another
/// test's thread, which captures nothing, would turn the event off for the
/// test that captures it. With two it asks them all.
static SECOND_DISPATCHER: OnceLock<tracing::Dispatch> = OnceLock::new();

/// Runs `f` and returns its result with every INFO event it logged, one line
/// each: the message, then `name=value` for each other field.
pub(crate) fn capture_info<T>(f: impl FnOnce() -> T) -> (T, Vec<String>) {
    SECOND_DISPATCHER.get_or_init(|| tracing::Dispatch::new(Capture::default()));
    let capture = Capture::default();
    let lines = Arc::clone(&capture.lines);
    let result = tracing::subscriber::with_default(capture, f);
    let lines = std::mem::take(&mut *lines.lock().unwrap());
    (result, lines)
}

/// A subscriber that keeps INFO events as text and ignores spans.
#[derive(Default)]
struct Capture {
    lines: Arc<Mutex<Vec<String>>>,
}

impl tracing::Subscriber for Capture {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        if *event.metadata().level() != tracing::Level::INFO {
            return;
        }
        let mut line = LineVisitor::default();
        event.record(&mut line);
        let LineVisitor { message, fields } = line;
        let line = std::iter::once(message).chain(fields).collect::<Vec<_>>();
        self.lines.lock().unwrap().push(line.join(" "));
    }

    fn enter(&self, _: &tracing::span::Id) {}

    fn exit(&self, _: &tracing::span::Id) {}
}

/// Collects an event's message and its other fields as `name=value`.
#[derive(Default)]
struct LineVisitor {
    message: String,
    fields: Vec<String>,
}

impl tracing::field::Visit for LineVisitor {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.message = format!("{value:?}");
        } else {
            self.fields.push(format!("{}={value:?}", field.name()));
        }
    }

    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "message" {
            value.clone_into(&mut self.message);
        } else {
            self.fields.push(format!("{}={value}", field.name()));
        }
    }
}

/// The notifications and bells among `messages`.
pub(crate) fn notices(mut messages: Vec<ServerMessage>) -> Vec<ServerMessage> {
    messages.retain(|msg| {
        matches!(
            msg,
            ServerMessage::Notification { .. } | ServerMessage::Bell
        )
    });
    messages
}

/// The notification of `title` and `text` by OSC 777.
pub(crate) fn osc777(title: &str, text: &str) -> ServerMessage {
    ServerMessage::Notification {
        sequence: NotificationSequence::Osc777,
        title: title.to_owned(),
        text: text.to_owned(),
    }
}

/// The notification commands `state` queued since its effects were last
/// taken, which drops the other effects.
pub(crate) fn notification_commands(state: &mut State) -> Vec<JobStart> {
    let effects = state.take_effects().into_iter();
    effects
        .filter_map(|effect| match effect {
            Effect::Notify(start) => Some(start),
            _ => None,
        })
        .collect()
}

/// Whether the last of `messages` that sets a terminal's modes has it report
/// its focus, if one does.
pub(crate) fn last_focus_request(messages: Vec<ServerMessage>) -> Option<bool> {
    messages.into_iter().rev().find_map(|msg| match msg {
        ServerMessage::HostModes { focus_events, .. } => Some(focus_events),
        _ => None,
    })
}

/// The characters of row `row` of `grid`.
pub(crate) fn row_text(grid: &Grid, row: u16) -> String {
    let cols = usize::from(grid.size.cols);
    let start = usize::from(row) * cols;
    grid.cells[start..start + cols]
        .iter()
        .map(|c| c.ch)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note() {
        tracing::info!("noted");
    }

    #[test]
    fn an_event_first_logged_on_another_thread_is_still_captured() {
        let ((), lines) = capture_info(|| {
            std::thread::spawn(note).join().expect("no panic");
            note();
        });
        assert_eq!(lines, ["noted"]);
    }
}
