//! Test doubles shared by the state and event loop tests.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use flummux_config::{BindingSpec, Config, Origin, Table};
use flummux_protocol::Size;
use tokio::sync::watch;

use crate::bindings::KeyTable;
pub(crate) use crate::clock::ManualClock;
use crate::model::PaneId;
use crate::pty::input::{self, Drain};
use crate::pty::{PaneHandle, PaneSpawner, ProcessProbe, SpawnError, SpawnSpec};
use crate::settings::{LoadError, ServerConfig, SettingsError};
use crate::state::{ReloadEnv, State};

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

    /// The next write, waiting for one; `None` once the pane's handle is
    /// gone, which frees whatever was still queued.
    pub(crate) async fn next_write(&mut self) -> Option<Vec<u8>> {
        self.input.recv().await
    }
}

/// What every fake pane reports as its foreground process, which the test
/// may change at any time.
pub(crate) type Foreground = Arc<Mutex<Option<String>>>;

/// A probe that reports the name its test last set.
#[derive(Debug, Default)]
pub(crate) struct FixedProbe(pub(crate) Foreground);

impl ProcessProbe for FixedProbe {
    fn command(&self) -> Option<String> {
        self.0.lock().unwrap().clone()
    }
}

/// Records spawns and keeps each pane's writer end for the test.
struct FakeSpawner {
    backlog_bytes: usize,
    foreground: Foreground,
    spawned: Spawned,
    receivers: Receivers,
}

impl PaneSpawner for FakeSpawner {
    fn spawn(
        &mut self,
        pane: PaneId,
        spec: SpawnSpec,
        size: Size,
    ) -> Result<PaneHandle, SpawnError> {
        spec.check()?;
        let (input_tx, input) = input::channel(self.backlog_bytes);
        let (size_tx, size_rx) = watch::channel(size);
        let probe = Box::new(FixedProbe(Arc::clone(&self.foreground)));
        let (handle, _alive_rx) = PaneHandle::new(input_tx, size_tx, probe);
        self.spawned.lock().unwrap().push((pane, spec, size));
        let fake = FakePane {
            input,
            size: size_rx,
        };
        self.receivers.lock().unwrap().insert(pane, fake);
        Ok(handle)
    }
}

/// The built-in configuration with `/bin/sh` as the shell.
pub(crate) fn test_config() -> ServerConfig {
    ServerConfig::defaults(Some("/bin/sh"))
}

/// A state run by `config` whose panes are fakes with input backlogs of
/// `backlog_bytes` bytes, and the clock the state reads.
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
    let spawned = Spawned::default();
    let receivers = Receivers::default();
    let fake = FakeSpawner {
        backlog_bytes,
        foreground,
        spawned: Arc::clone(&spawned),
        receivers: Arc::clone(&receivers),
    };
    let env = vec![("FLUMMUX".to_owned(), "sock,1".to_owned())];
    let clock = ManualClock::default();
    let state = State::new(
        config,
        Box::new(fake),
        env,
        Box::new(clock.clone()),
        ReloadEnv::default(),
    );
    (state, spawned, receivers, clock)
}

/// The configuration `toml` describes, resolved with `/bin/sh` as the shell.
pub(crate) fn config_from(toml: &str) -> ServerConfig {
    let config = flummux_config::parse(toml).expect("valid test configuration");
    ServerConfig::resolve(&config, Some("/bin/sh")).expect("resolvable test configuration")
}

/// A reload failure for the file at `path`.
pub(crate) fn load_error(path: &str) -> LoadError {
    LoadError::Settings {
        path: path.into(),
        source: SettingsError::option("prefix", "bad"),
    }
}

/// A key table under `prefix` and `prefix2` with the default bindings and the
/// user's `extra` entries, `(table, key, command, repeat)`, over them.
pub(crate) fn key_table(
    prefix: &str,
    prefix2: &str,
    escape_time_ms: u32,
    extra: &[(Table, &str, &str, bool)],
) -> KeyTable {
    let mut config = Config::default();
    config.options.prefix = prefix.into();
    let mut specs = config.bindings().expect("the defaults flatten");
    for &(table, key, command, repeat) in extra {
        let key = key.to_string();
        let origin = match table {
            Table::Prefix => Origin::Binding { key: key.clone() },
            Table::Root => Origin::RootBinding { key: key.clone() },
        };
        specs.push(BindingSpec {
            table,
            key,
            command: Some(command.into()),
            repeat,
            origin,
        });
    }
    KeyTable::from_specs(prefix, prefix2, 500, escape_time_ms, &specs).expect("valid configuration")
}
