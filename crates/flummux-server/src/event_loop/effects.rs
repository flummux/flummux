//! Work the state task starts and never waits for: loads and pane starts on
//! blocking threads, and pane events forwarded to its inbox.

use std::sync::Arc;

use tokio::sync::mpsc;
use tokio::task::JoinError;

use super::{PANE_EVENTS, StateMsg};
use crate::clock::SystemClock;
use crate::pty::{PaneEvent, PtySpawner, SpawnError};
use crate::settings::{LoadError, ServerConfig, load_server_config};
use crate::state::{Effect, ReloadEnv, State};

/// Starts the work the state queued. Nothing here waits: each load and each
/// pane's start runs on a blocking thread and posts its result to the inbox.
pub(super) fn run_effects(state: &mut State, inbox: &mpsc::WeakSender<StateMsg>) {
    for effect in state.take_effects() {
        if inbox.upgrade().is_none() {
            tracing::debug!("the server is stopping; queued work dropped");
            return;
        }
        let inbox = inbox.clone();
        match effect {
            Effect::LoadConfig { seq, source } => {
                let shell = state.shell_env();
                let load = move || load_server_config(&source, shell.as_deref());
                let report = move |loaded: Result<_, JoinError>| StateMsg::ConfigLoaded {
                    seq,
                    result: Box::new(loaded.map_err(LoadError::from).and_then(|result| result)),
                };
                tokio::spawn(off_the_state_task(load, report, inbox));
            }
            Effect::StartPane(start) => {
                let pane = start.pane;
                let spawner = state.spawner();
                let report = move |started: Result<_, JoinError>| StateMsg::PaneStarted {
                    pane,
                    result: started.map_err(SpawnError::Interrupted).and_then(|r| r),
                };
                tokio::spawn(off_the_state_task(
                    move || spawner.spawn(start),
                    report,
                    inbox,
                ));
            }
        }
    }
}

/// Does `work` on a blocking thread and posts what `report` makes of the
/// result to `inbox`, unless the server has stopped listening. `inbox` stays
/// weak while `work` runs, so the work cannot keep the channel open.
async fn off_the_state_task<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    report: impl FnOnce(Result<T, JoinError>) -> StateMsg,
    inbox: mpsc::WeakSender<StateMsg>,
) {
    let done = tokio::task::spawn_blocking(work).await;
    let posted = match inbox.upgrade() {
        Some(inbox) => inbox.send(report(done)).await.is_ok(),
        None => false,
    };
    if !posted {
        tracing::debug!("the server stopped before work off the state task finished");
    }
}

/// A state whose panes run on real PTYs and report to `inbox`, for
/// [`run_state`](super::run_state) to consume.
///
/// The receiver of `teardowns` sees that channel close once the state is
/// dropped, no pane start is in flight and every pane's teardown has ended:
/// its process reaped, or a failure to reap it logged.
pub(crate) fn pty_state(
    config: ServerConfig,
    pane_env: Vec<(String, String)>,
    reload: ReloadEnv,
    inbox: &mpsc::Sender<StateMsg>,
    teardowns: mpsc::Sender<()>,
) -> State {
    let spawner = PtySpawner::new(forward_pane_events(inbox.clone()), teardowns);
    State::new(
        config,
        Arc::new(spawner),
        pane_env,
        Box::new(SystemClock),
        reload,
    )
}

/// A channel for pane events whose contents are passed on to the state in
/// order. It waits when the state's inbox is full. Each pane's reader also
/// waits until its last read is fed, so a pane printing faster than the
/// state can keep up is slowed down rather than buffered without bound. The
/// state never sends to panes on this path, so it cannot stall.
fn forward_pane_events(inbox: mpsc::Sender<StateMsg>) -> mpsc::Sender<PaneEvent> {
    let (tx, mut rx) = mpsc::channel(PANE_EVENTS);
    tokio::spawn(async move {
        while let Some(event) = rx.recv().await {
            if inbox.send(StateMsg::Pane(event)).await.is_err() {
                break;
            }
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::time::timeout;

    use super::*;

    /// Only a guard against hangs: every wait below ends on a condition.
    const GUARD: Duration = Duration::from_secs(10);

    #[tokio::test]
    async fn work_still_running_does_not_keep_the_inbox_open() {
        let (inbox, mut rx) = mpsc::channel(1);
        let (release, held) = std::sync::mpsc::channel::<()>();
        let work = move || held.recv().is_ok();
        let report = |_| StateMsg::Turn;
        let task = tokio::spawn(off_the_state_task(work, report, inbox.downgrade()));
        drop(inbox);
        let closed = timeout(GUARD, rx.recv()).await;
        assert!(
            closed
                .expect("the inbox closes while the work runs")
                .is_none()
        );
        release.send(()).expect("the work is waiting");
        timeout(GUARD, task)
            .await
            .expect("the work ends")
            .expect("the task does not panic");
    }
}
