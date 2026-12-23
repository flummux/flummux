//! Running one `#(command)` of a status format: `/bin/sh -c` in its own
//! process group, with its output and its time bounded, keeping only the
//! last line it printed.

use std::process::Stdio;
use std::time::Duration;

use rustix::io::Errno;
use rustix::process::{Pid, Signal, kill_process_group};
use tokio::io::AsyncReadExt;
use tokio::process::{Child, ChildStdout, Command};
use tokio::sync::watch;
use tokio::time::{Instant, timeout_at};

use crate::model::PANE_VAR;

/// What to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct JobStart {
    /// The command, as `/bin/sh -c` takes it.
    pub(crate) command: String,
    /// Variables added for the command to the server's environment, less any
    /// pane id in it ([`PANE_VAR`]).
    pub(crate) env: Vec<(String, String)>,
}

/// How far a run may go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct JobLimits {
    /// How long after its start the run is killed.
    pub(crate) timeout: Duration,
    /// The most bytes of its output read.
    pub(crate) read: usize,
    /// The most bytes of its last line kept.
    pub(crate) kept: usize,
}

impl JobLimits {
    /// The limits of a status command: 10 seconds, 64 KiB read, 1024 bytes
    /// kept.
    pub(crate) const DEFAULT: JobLimits = JobLimits {
        timeout: Duration::from_secs(10),
        read: 65_536,
        kept: 1024,
    };
}

/// Ends every status run made with one of its [`Runs`]: each one still
/// going is dropped, which kills its process group.
#[derive(Debug)]
pub(crate) struct RunsStop(watch::Sender<()>);

/// What status runs watch to know when to stop. Each run holds a clone
/// until it has ended, its process group killed if it had to be.
#[derive(Debug, Clone)]
pub(crate) struct Runs(watch::Receiver<()>);

/// A run that its [`RunsStop`] ended before it did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stopped;

/// A [`RunsStop`] and the [`Runs`] it stops.
pub(crate) fn runs() -> (RunsStop, Runs) {
    let (stop, runs) = watch::channel(());
    (RunsStop(stop), Runs(runs))
}

impl RunsStop {
    /// Stops every run, and waits until `deadline` at most for each one to
    /// have ended. Says whether they all had.
    pub(crate) async fn stop_by(self, deadline: Instant) -> bool {
        self.0.send_replace(());
        timeout_at(deadline, self.0.closed()).await.is_ok()
    }
}

impl Runs {
    /// [`run_job`] of `start` within `limits`, or [`Stopped`] once the run
    /// is dropped, its group killed, if the [`RunsStop`] stops it or is
    /// dropped first. A run stopped before it is first polled never spawns
    /// its shell.
    pub(crate) async fn run(
        mut self,
        start: JobStart,
        limits: JobLimits,
    ) -> Result<Option<String>, Stopped> {
        tokio::select! {
            biased;
            _ = self.0.changed() => Err(Stopped),
            output = run_job(start, limits) => Ok(output),
        }
    }
}

/// Runs `start` within `limits` and gives the last line it printed, or
/// `None` when it printed none or could not be started. When the read stops
/// short of end of file, or the shell has not exited by the deadline, its
/// process group is killed; the shell is always reaped. A run dropped before
/// it has reaped its shell, as when the server stops, has its process group
/// killed too.
///
/// The command gets the server's environment without a [`PANE_VAR`] the
/// server inherited, which would name a pane of another server.
pub(crate) async fn run_job(start: JobStart, limits: JobLimits) -> Option<String> {
    let deadline = Instant::now() + limits.timeout;
    let spawned = Command::new("/bin/sh")
        .arg("-c")
        .arg(&start.command)
        .env_remove(PANE_VAR)
        .envs(start.env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .kill_on_drop(true)
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(err) => {
            tracing::warn!(command = %start.command, %err, "cannot run a status command");
            return None;
        }
    };
    let mut guard = GroupGuard(leader_of(&child));
    let (read, at_end) = match child.stdout.take() {
        Some(stdout) => read_bounded(stdout, limits.read, deadline).await,
        None => (Vec::new(), false),
    };
    if !at_end || timeout_at(deadline, child.wait()).await.is_err() {
        kill_group(&mut child);
    }
    if let Err(err) = child.wait().await {
        tracing::warn!(command = %start.command, %err, "cannot reap a status command");
    }
    guard.0 = None;
    last_line(&read, at_end, limits.kept)
}

/// Reads `stdout` until its end, `bound` bytes or `deadline`, whichever
/// comes first. Gives what was read and whether the end was reached.
async fn read_bounded(mut stdout: ChildStdout, bound: usize, deadline: Instant) -> (Vec<u8>, bool) {
    let mut read = Vec::new();
    let mut chunk = [0; 4096];
    while read.len() < bound {
        let room = chunk.len().min(bound - read.len());
        match timeout_at(deadline, stdout.read(&mut chunk[..room])).await {
            Ok(Ok(0)) => return (read, true),
            Ok(Ok(n)) => read.extend_from_slice(&chunk[..n]),
            Ok(Err(err)) => {
                tracing::debug!(%err, "cannot read a status command's output");
                break;
            }
            Err(_) => break,
        }
    }
    (read, false)
}

/// The process id of `child`, which leads its process group, while it is
/// not reaped.
fn leader_of(child: &Child) -> Option<Pid> {
    child
        .id()
        .and_then(|id| i32::try_from(id).ok())
        .and_then(Pid::from_raw)
}

/// Sends `SIGKILL` to the process group `child` leads. `child` is not reaped
/// yet, so its pid cannot name anyone else's group; a group with no one
/// left in it is not an error.
fn kill_group(child: &mut Child) {
    let Some(leader) = leader_of(child) else {
        return;
    };
    if !kill_led_group(leader) {
        tracing::warn!("killing a status command's leader instead");
        if let Err(err) = child.start_kill() {
            tracing::warn!(%err, "cannot kill a status command");
        }
    }
}

/// Sends `SIGKILL` to the process group `leader` leads, and says whether
/// the group is gone: killed, or empty already.
fn kill_led_group(leader: Pid) -> bool {
    match kill_process_group(leader, Signal::KILL) {
        Ok(()) | Err(Errno::SRCH) => true,
        Err(err) => {
            tracing::warn!(%err, "cannot kill a status command's group");
            false
        }
    }
}

/// The leader of a run's process group until the run has reaped it. A run
/// dropped before then kills the group on the way out: dropping its
/// [`Child`] would kill the shell alone, and the rest of the group would
/// outlive the run.
struct GroupGuard(Option<Pid>);

impl Drop for GroupGuard {
    fn drop(&mut self) {
        if let Some(leader) = self.0 {
            kill_led_group(leader);
        }
    }
}

/// The last complete line of `read`, or its final partial one when the
/// output ended (`at_end`), as lossy UTF-8 cut to `kept` bytes at a
/// character boundary. `None` when there is no such line.
fn last_line(read: &[u8], at_end: bool, kept: usize) -> Option<String> {
    let lines = if at_end {
        read
    } else {
        let end = read
            .iter()
            .rposition(|&b| b == b'\n')
            .map_or(0, |at| at + 1);
        &read[..end]
    };
    if lines.is_empty() {
        return None;
    }
    let body = lines.strip_suffix(b"\n").unwrap_or(lines);
    let start = body
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |at| at + 1);
    let mut line = String::from_utf8_lossy(&body[start..]).into_owned();
    let mut end = kept.min(line.len());
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    line.truncate(end);
    Some(line)
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use rustix::fs::{Mode, OFlags, fcntl_setfl, open};
    use tokio::time::timeout;

    use super::*;

    /// How long a test waits for what must happen well before it.
    const GUARD: Duration = Duration::from_secs(10);

    async fn run_with(command: &str, env: &[(&str, &str)], limits: JobLimits) -> Option<String> {
        let start = JobStart {
            command: command.to_owned(),
            env: env
                .iter()
                .map(|&(k, v)| (k.to_owned(), v.to_owned()))
                .collect(),
        };
        timeout(GUARD, run_job(start, limits))
            .await
            .expect("the run returns")
    }

    async fn run(command: &str) -> Option<String> {
        run_with(command, &[], JobLimits::DEFAULT).await
    }

    #[tokio::test]
    async fn the_last_line_is_kept() {
        assert_eq!(run("printf 'a\\nb\\n'").await.as_deref(), Some("b"));
    }

    #[tokio::test]
    async fn a_last_line_without_newline_counts_at_end_of_file() {
        assert_eq!(run("printf 'a\\nb'").await.as_deref(), Some("b"));
    }

    #[tokio::test]
    async fn nothing_printed_is_none() {
        assert_eq!(run("true").await, None);
    }

    #[test]
    fn the_kept_line_is_cut_at_a_character() {
        let read = format!("{}é\n", "x".repeat(1023));
        let kept = last_line(read.as_bytes(), true, 1024);
        assert_eq!(kept, Some("x".repeat(1023)));
    }

    #[test]
    fn a_partial_line_counts_only_at_the_end() {
        assert_eq!(last_line(b"a\nb", false, 1024).as_deref(), Some("a"));
        assert_eq!(last_line(b"ab", false, 1024), None);
    }

    #[tokio::test]
    async fn a_flood_is_read_to_the_bound() {
        let limits = JobLimits {
            read: 4096,
            ..JobLimits::DEFAULT
        };
        assert_eq!(run_with("yes", &[], limits).await.as_deref(), Some("y"));
    }

    /// A new fifo in `dir`.
    fn make_fifo(dir: &std::path::Path) -> std::path::PathBuf {
        let path = dir.join("held");
        let made = std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap();
        assert!(made.success());
        path
    }

    /// A fifo in `dir` and its read end, blocking, opened before any
    /// writer has it.
    fn fifo_in(dir: &std::path::Path) -> (String, std::fs::File) {
        let path = make_fifo(dir);
        let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let fd = open(&path, flags, Mode::empty()).unwrap();
        fcntl_setfl(&fd, OFlags::empty()).unwrap();
        (path.to_str().unwrap().to_owned(), fd.into())
    }

    #[tokio::test]
    async fn a_run_that_hangs_is_killed_with_its_group() {
        let dir = tempfile::tempdir().unwrap();
        let (fifo, mut held) = fifo_in(dir.path());
        let limits = JobLimits {
            timeout: Duration::from_secs(1),
            ..JobLimits::DEFAULT
        };
        let command = "exec 3>\"$HELD\"; sleep 30 & echo up; wait";
        let output = run_with(command, &[("HELD", &fifo)], limits).await;
        assert_eq!(output.as_deref(), Some("up"), "the fifo is held");
        let closed = tokio::task::spawn_blocking(move || held.read_to_end(&mut Vec::new()));
        timeout(GUARD, closed)
            .await
            .expect("every process of the group that held the fifo is gone")
            .unwrap()
            .unwrap();
    }

    /// A run of a command that forks a process which keeps `fifo` open,
    /// says `up` on it and sleeps.
    fn holding(fifo: &std::path::Path) -> JobStart {
        JobStart {
            command: "exec 3>\"$HELD\"; (echo up >&3; exec sleep 30) & wait".to_owned(),
            env: vec![("HELD".to_owned(), fifo.to_str().unwrap().to_owned())],
        }
    }

    /// Opens `fifo` and waits for the run of [`holding`] to say `up` on it.
    /// Past `guard` it releases its blocked reader and panics.
    async fn when_up(fifo: std::path::PathBuf, guard: Duration) -> std::fs::File {
        let path = fifo.clone();
        let mut reader = tokio::task::spawn_blocking(move || {
            let mut held = std::fs::File::open(&fifo)?;
            let mut up = [0; 3];
            held.read_exact(&mut up).map(|()| held)
        });
        if let Ok(held) = timeout(guard, &mut reader).await {
            return held.unwrap().unwrap();
        }
        // A FIFO opened for reading and writing never blocks, on Linux or
        // macOS, so this frees the reader's open and its read.
        let mut release = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        std::io::Write::write_all(&mut release, b"bad").unwrap();
        let _ = reader.await;
        panic!("the command did not start");
    }

    #[tokio::test]
    #[should_panic(expected = "the command did not start")]
    async fn a_command_that_never_starts_fails_the_wait() {
        let dir = tempfile::tempdir().unwrap();
        when_up(make_fifo(dir.path()), Duration::from_millis(50)).await;
    }

    /// Waits for every writer of `held` to be gone.
    async fn assert_closed(mut held: std::fs::File) {
        let closed = tokio::task::spawn_blocking(move || held.read_to_end(&mut Vec::new()));
        timeout(GUARD, closed)
            .await
            .expect("every process of the run's group is gone")
            .unwrap()
            .unwrap();
    }

    #[tokio::test]
    async fn a_run_dropped_midway_has_its_group_killed() {
        let dir = tempfile::tempdir().unwrap();
        let fifo = make_fifo(dir.path());
        let run = tokio::spawn(run_job(holding(&fifo), JobLimits::DEFAULT));
        let held = when_up(fifo, GUARD).await;
        run.abort();
        assert!(run.await.unwrap_err().is_cancelled());
        assert_closed(held).await;
    }

    #[tokio::test]
    async fn stopping_the_runs_waits_until_each_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let fifo = make_fifo(dir.path());
        let (stop, runs) = runs();
        let run = tokio::spawn(runs.run(holding(&fifo), JobLimits::DEFAULT));
        let held = when_up(fifo, GUARD).await;
        assert!(stop.stop_by(Instant::now() + GUARD).await, "the run ended");
        assert_eq!(run.await.unwrap(), Err(Stopped));
        assert_closed(held).await;
    }

    #[tokio::test]
    async fn a_run_stopped_before_it_starts_never_starts() {
        let start = JobStart {
            command: "true\0".to_owned(),
            env: Vec::new(),
        };
        for _ in 0..64 {
            let (stop, runs) = runs();
            drop(stop);
            assert_eq!(
                runs.run(start.clone(), JobLimits::DEFAULT).await,
                Err(Stopped)
            );
        }
    }

    #[tokio::test]
    async fn the_environment_reaches_the_command() {
        let output = run_with("echo \"$FLUMMUX\"", &[("FLUMMUX", "x")], JobLimits::DEFAULT).await;
        assert_eq!(output.as_deref(), Some("x"));
    }
}
