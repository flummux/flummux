//! Test doubles shared by the state and event loop tests.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use flummux_config::{BindingSpec, Config, Origin, Table};
use flummux_protocol::Size;
use tokio::sync::mpsc;

use crate::bindings::KeyTable;
pub(crate) use crate::clock::ManualClock;
use crate::model::PaneId;
use crate::pty::{PaneHandle, PaneRequest, PaneSpawner, ProcessProbe, SpawnError, SpawnSpec};
use crate::settings::{LoadError, ServerConfig, SettingsError};
use crate::state::{ReloadEnv, State};

/// Every spawn the fake was asked for, in order.
pub(crate) type Spawned = Arc<Mutex<Vec<(PaneId, SpawnSpec, Size)>>>;
/// The request queue of every pane the fake started.
pub(crate) type Receivers = Arc<Mutex<HashMap<PaneId, mpsc::Receiver<PaneRequest>>>>;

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

/// Records spawns and keeps each pane's request receiver for the test.
struct FakeSpawner {
    capacity: usize,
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
        let (tx, rx) = mpsc::channel(self.capacity);
        let (handle, _alive_rx) =
            PaneHandle::new(tx, Box::new(FixedProbe(Arc::clone(&self.foreground))));
        self.spawned.lock().unwrap().push((pane, spec, size));
        self.receivers.lock().unwrap().insert(pane, rx);
        Ok(handle)
    }
}

/// The built-in configuration with `/bin/sh` as the shell.
pub(crate) fn test_config() -> ServerConfig {
    ServerConfig::defaults(Some("/bin/sh"))
}

/// A state run by `config` whose panes are fakes with request queues of
/// `capacity`, and the clock the state reads.
pub(crate) fn fake_state(
    config: ServerConfig,
    capacity: usize,
) -> (State, Spawned, Receivers, ManualClock) {
    fake_state_running(config, capacity, Foreground::default())
}

/// Like [`fake_state`], with every pane's foreground process named by
/// `foreground`.
pub(crate) fn fake_state_running(
    config: ServerConfig,
    capacity: usize,
    foreground: Foreground,
) -> (State, Spawned, Receivers, ManualClock) {
    let spawned = Spawned::default();
    let receivers = Receivers::default();
    let fake = FakeSpawner {
        capacity,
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
