//! Work the state task starts and never waits for: loads, pane starts,
//! checks of directories, waits' searches, listings of what agents did and
//! reads of the time zone on blocking threads, status and notification
//! commands as tasks, and pane events forwarded to its inbox.

use std::sync::Arc;

use tokio::sync::mpsc;
use tokio::task::JoinError;

use super::command_line::activity_listing;
use super::{PANE_EVENTS, StateMsg};
use crate::clock::SystemClock;
use crate::job::{JobLimits, JobStart, Runs};
use crate::local_time::{self, Zone};
use crate::pty::{PaneEvent, PtySpawner, SpawnError};
use crate::settings::{ConfigLoader, LoadError, ServerConfig};
use crate::start_dir;
use crate::state::{Effect, Matcher, State, StatusReport, StatusWork};

/// Where the work the state starts goes.
#[derive(Debug, Clone)]
pub(crate) struct Outlet {
    /// Where its results are posted. Weak, so work still running off the
    /// state task (a load, a pane's start) cannot keep the loop's own
    /// channel open.
    pub(crate) inbox: mpsc::WeakSender<StateMsg>,
    /// What the runs of its commands watch to know when to stop.
    pub(crate) runs: Runs,
}

/// Starts the work the state queued. Nothing here waits: each load, each
/// pane's start, each check of a directory, each search, each listing of what
/// agents did and each read of the time zone runs on a blocking thread, each
/// status run as a task, and posts its result to the outlet's inbox. Each
/// notification command runs as a task and posts nothing.
pub(super) fn run_effects(state: &mut State, outlet: &Outlet) {
    for effect in state.take_effects() {
        if outlet.inbox.upgrade().is_none() {
            tracing::debug!("the server is stopping; queued work dropped");
            return;
        }
        let inbox = outlet.inbox.clone();
        match effect {
            Effect::LoadConfig { seq, loader } => {
                let report = move |loaded: Result<_, JoinError>| StateMsg::ConfigLoaded {
                    seq,
                    result: Box::new(loaded.map_err(LoadError::Task).and_then(|result| result)),
                };
                tokio::spawn(off_the_state_task(move || loader.load(), report, inbox));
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
            Effect::CheckDirectory { pane, id, dir } => {
                let report = move |checked: Result<_, JoinError>| StateMsg::DirectoryChecked {
                    pane,
                    id,
                    result: checked.map_err(SpawnError::Interrupted).and_then(|r| r),
                };
                tokio::spawn(off_the_state_task(
                    move || start_dir::check(&dir),
                    report,
                    inbox,
                ));
            }
            Effect::Match(matcher) => {
                tokio::spawn(search_off_the_state_task(matcher, inbox));
            }
            Effect::WriteActivity {
                ticket,
                rows,
                dropped,
            } => {
                let report = move |written: Result<_, JoinError>| StateMsg::ActivityWritten {
                    ticket,
                    result: written.map_err(|err| format!("the listing was not written: {err}")),
                };
                let write = move || activity_listing(&rows, dropped, local_time::date_and_time);
                tokio::spawn(off_the_state_task(write, report, inbox));
            }
            Effect::ReadZone(client) => {
                let report = move |read: Result<_, JoinError>| {
                    let zone = read.unwrap_or_else(|err| {
                        tracing::warn!(%err, "reading the time zone did not finish");
                        Zone::default()
                    });
                    StateMsg::ZoneRead { client, zone }
                };
                tokio::spawn(off_the_state_task(Zone::system, report, inbox));
            }
            Effect::Notify(start) => run_notification_command(start, outlet.runs.clone()),
            Effect::Status(work) => do_status_work(work, outlet),
        }
    }
}

/// Runs the notification command `start` as a task, until `runs` are stopped
/// at the latest. What it prints is dropped.
fn run_notification_command(start: JobStart, runs: Runs) {
    tokio::spawn(async move {
        if runs.run(start, JobLimits::DEFAULT).await.is_err() {
            tracing::debug!("a notification command was stopped with the server");
        }
    });
}

/// Starts `work` for the status line: the clock is read on a blocking thread,
/// and a command runs as a task. Each posts its result to the outlet's inbox.
fn do_status_work(work: StatusWork, outlet: &Outlet) {
    let inbox = outlet.inbox.clone();
    match work {
        StatusWork::ReadClock(read) => {
            let report = move |done: Result<_, JoinError>| match done {
                Ok(time) => Some(StateMsg::Status(StatusReport::Clock { read, time })),
                Err(err) => {
                    tracing::warn!(%err, "reading the local time did not finish");
                    None
                }
            };
            tokio::spawn(off_the_state_task(local_time::now, report, inbox));
        }
        StatusWork::Run(run, start) => {
            let runs = outlet.runs.clone();
            tokio::spawn(async move {
                let Ok(output) = runs.run(start, JobLimits::DEFAULT).await else {
                    tracing::debug!("a status command was stopped with the server");
                    return;
                };
                let report = StatusReport::Job { run, output };
                if !post(&inbox, StateMsg::Status(report)).await {
                    tracing::debug!("the server stopped before a status command ended");
                }
            });
        }
    }
}

/// Does `work` on a blocking thread and posts what `report` makes of the
/// result to `inbox`, if it makes a message, unless the server has stopped
/// listening. `inbox` stays weak while `work` runs, so the work cannot keep
/// the channel open. If `work` panics or is cancelled, `report` gets the
/// [`JoinError`] in place of its result.
async fn off_the_state_task<T: Send + 'static, M: Into<Option<StateMsg>>>(
    work: impl FnOnce() -> T + Send + 'static,
    report: impl FnOnce(Result<T, JoinError>) -> M,
    inbox: mpsc::WeakSender<StateMsg>,
) {
    let done = tokio::task::spawn_blocking(work).await;
    let Some(msg) = report(done).into() else {
        return;
    };
    if !post(&inbox, msg).await {
        tracing::debug!("the server stopped before work off the state task finished");
    }
}

/// Posts `msg` to `inbox` unless the server has stopped listening, and says
/// whether it was posted.
async fn post(inbox: &mpsc::WeakSender<StateMsg>, msg: StateMsg) -> bool {
    match inbox.upgrade() {
        Some(inbox) => inbox.send(msg).await.is_ok(),
        None => false,
    }
}

/// Runs `matcher` until its wait ends or it matches, and posts what it
/// reports to `inbox`, unless the server has stopped listening.
///
/// Each search runs on a blocking thread, because one can take long enough
/// to hold up the other tasks of an async worker. Searches are bounded
/// work that ends on its own, which is what tokio's blocking pool is for,
/// and between them the matcher is an idle task that holds no thread. One
/// search runs at a time for each wait. A search still running when its
/// wait ends, by a cancel among other things, finishes, and the state
/// ignores its report; the wait's place among an agent's 32 is free at
/// once, so a new wait's searches can run beside it. The count of waits
/// therefore does not bound how many searches run at once.
async fn search_off_the_state_task(mut matcher: Matcher, inbox: mpsc::WeakSender<StateMsg>) {
    while let Some(chunk) = matcher.next().await {
        let searched = tokio::task::spawn_blocking(move || {
            let report = matcher.search(chunk);
            (matcher, report)
        })
        .await;
        let report = match searched {
            Ok((searching, report)) => {
                matcher = searching;
                report
            }
            Err(err) => {
                tracing::warn!(%err, "a wait's search did not finish");
                return;
            }
        };
        let Some(report) = report else { continue };
        if !post(&inbox, StateMsg::WaitSearched(report)).await {
            tracing::debug!("the server stopped before a wait's search was reported");
            return;
        }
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
    reload: ConfigLoader,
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
