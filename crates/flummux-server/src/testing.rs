//! Test doubles shared by the state and event loop tests.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use flummux_protocol::Size;
use tokio::sync::mpsc;

pub(crate) use crate::clock::ManualClock;
use crate::model::PaneId;
use crate::policy::Policy;
use crate::pty::{PaneHandle, PaneRequest, PaneSpawner, SpawnError, SpawnSpec};
use crate::state::State;

/// Every spawn the fake was asked for, in order.
pub(crate) type Spawned = Arc<Mutex<Vec<(PaneId, SpawnSpec, Size)>>>;
/// The request queue of every pane the fake started.
pub(crate) type Receivers = Arc<Mutex<HashMap<PaneId, mpsc::Receiver<PaneRequest>>>>;

/// Records spawns and keeps each pane's request receiver for the test.
struct FakeSpawner {
    capacity: usize,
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
        let (handle, _alive_rx) = PaneHandle::new(tx);
        self.spawned.lock().unwrap().push((pane, spec, size));
        self.receivers.lock().unwrap().insert(pane, rx);
        Ok(handle)
    }
}

/// A state whose panes are fakes with request queues of `capacity`, running
/// `/bin/sh` by default with `TERM=xterm`, and the clock the state reads.
pub(crate) fn fake_state(
    policy: Policy,
    capacity: usize,
) -> (State, Spawned, Receivers, ManualClock) {
    let spawned = Spawned::default();
    let receivers = Receivers::default();
    let fake = FakeSpawner {
        capacity,
        spawned: Arc::clone(&spawned),
        receivers: Arc::clone(&receivers),
    };
    let env = vec![("TERM".to_owned(), "xterm".to_owned())];
    let clock = ManualClock::default();
    let state = State::new(
        policy,
        Box::new(fake),
        vec!["/bin/sh".to_owned()],
        env,
        Box::new(clock.clone()),
    );
    (state, spawned, receivers, clock)
}
