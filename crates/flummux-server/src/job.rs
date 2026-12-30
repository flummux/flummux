//! Running one command: a `#(command)` of a status format with `/bin/sh -c`,
//! or a program with its arguments. It runs in its own process group, with
//! its output and its time bounded, and only the last line it printed is
//! kept.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use rustix::io::Errno;
use rustix::process::{Pid, Signal, kill_process_group};
use tokio::io::AsyncReadExt;
use tokio::process::{Child, ChildStdout, Command};
use tokio::sync::watch;
use tokio::task::spawn_blocking;
use tokio::time::{Instant, timeout_at};

use crate::model::PANE_VAR;
use crate::peer::to_pid;
use crate::start_dir;

/// What to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct JobStart {
    /// The command: a line for `/bin/sh -c`, or with `args` the program to
    /// run.
    pub(crate) command: String,
    /// The arguments of the program, which no shell reads. They are never
    /// logged, since they can hold what an agent asks.
    pub(crate) args: Option<Vec<String>>,
    /// The directory to run it in: when it cannot be used, or is `None`,
    /// `home`, then `/`.
    pub(crate) dir: Option<PathBuf>,
    /// The home directory, if known.
    pub(crate) home: Option<PathBuf>,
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
    /// The limits of every command: 10 seconds, 64 KiB read, 1024 bytes
    /// kept.
    pub(crate) const DEFAULT: JobLimits = JobLimits {
        timeout: Duration::from_secs(10),
        read: 65_536,
        kept: 1024,
    };
}

/// Ends every run made with one of its [`Runs`]: each one still
/// going is dropped, which kills its process group.
#[derive(Debug)]
pub(crate) struct RunsStop(watch::Sender<()>);

/// What runs watch to know when to stop. Each run holds a clone until it
/// has ended, its process group killed if it had to be.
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
    /// its command.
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
/// short of end of file, or the command has not exited by the deadline, its
/// process group is killed; the group's leader is always reaped. A run
/// dropped before it has reaped the leader, as when the server stops, has its
/// process group killed too.
///
/// The command gets the server's environment without a [`PANE_VAR`] the
/// server inherited, which would name a pane of another server, and `PWD`
/// names the directory it runs in. Finding that directory can block for as
/// long as a hung mount does, so it is done on a blocking thread and does not
/// count toward the timeout: a run that gave up on it would leave the thread
/// behind, one more at each tick.
pub(crate) async fn run_job(start: JobStart, limits: JobLimits) -> Option<String> {
    let JobStart { dir, home, .. } = start;
    let dir = match spawn_blocking(move || usable_dir(dir, home)).await {
        Ok(dir) => dir,
        Err(err) => {
            tracing::warn!(command = %start.command, %err, "cannot find a command's directory");
            return None;
        }
    };
    let deadline = Instant::now() + limits.timeout;
    let mut command = if let Some(args) = &start.args {
        let mut program = Command::new(&start.command);
        program.args(args);
        program
    } else {
        let mut shell = Command::new("/bin/sh");
        shell.arg("-c").arg(&start.command);
        shell
    };
    let spawned = command
        .env_remove(PANE_VAR)
        .envs(start.env)
        .current_dir(&dir)
        .env("PWD", &dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .kill_on_drop(true)
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(err) => {
            tracing::warn!(command = %start.command, %err, "cannot run a command");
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
        tracing::warn!(command = %start.command, %err, "cannot reap a command");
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
                tracing::debug!(%err, "cannot read a command's output");
                break;
            }
            Err(_) => break,
        }
    }
    (read, false)
}

/// The first of `dir`, `home` and `/` that a process can start in. It logs
/// nothing about those it passes over, since that would repeat at each tick.
///
/// May block: only for a blocking thread.
fn usable_dir(dir: Option<PathBuf>, home: Option<PathBuf>) -> PathBuf {
    [dir, home]
        .into_iter()
        .flatten()
        .find(|dir| start_dir::check(dir).is_ok())
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// The process id of `child`, which leads its process group, while it is
/// not reaped.
pub(crate) fn leader_of(child: &Child) -> Option<Pid> {
    child.id().and_then(to_pid)
}

/// Sends `SIGKILL` to the process group `child` leads. `child` is not reaped
/// yet, so its pid cannot name anyone else's group; a group with no one
/// left in it is not an error.
fn kill_group(child: &mut Child) {
    let Some(leader) = leader_of(child) else {
        return;
    };
    if !kill_led_group(leader) {
        tracing::warn!("killing a command's leader instead");
        if let Err(err) = child.start_kill() {
            tracing::warn!(%err, "cannot kill a command");
        }
    }
}

/// Sends `SIGKILL` to the process group `leader` leads, and says whether
/// the group is gone: killed, or empty already.
fn kill_led_group(leader: Pid) -> bool {
    match kill_process_group(leader, Signal::KILL) {
        Ok(()) | Err(Errno::SRCH) => true,
        Err(err) => {
            tracing::warn!(%err, "cannot kill a command's group");
            false
        }
    }
}

/// The leader of a run's process group until the run has reaped it. A run
/// dropped before then kills the group on the way out: dropping its
/// [`Child`] would kill the leader alone, and the rest of the group would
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
    let mut lines = read.rsplit(|&b| b == b'\n');
    let tail = lines.next()?;
    let line = if at_end && !tail.is_empty() {
        tail
    } else {
        lines.next()?
    };
    let mut line = String::from_utf8_lossy(line).into_owned();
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
    use std::path::Path;

    use tokio::time::timeout;

    use super::*;
    use crate::pty::fifo::{fifo, reading_end};

    /// How long a test waits for what must happen well before it.
    const GUARD: Duration = Duration::from_secs(10);

    /// A run of `command` with nothing else set.
    fn job(command: &str) -> JobStart {
        JobStart {
            command: command.to_owned(),
            args: None,
            dir: None,
            home: None,
            env: Vec::new(),
        }
    }

    async fn run_with(command: &str, env: &[(&str, &str)], limits: JobLimits) -> Option<String> {
        let start = JobStart {
            env: env
                .iter()
                .map(|&(k, v)| (k.to_owned(), v.to_owned()))
                .collect(),
            ..job(command)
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

    #[tokio::test]
    async fn a_program_gets_its_arguments_as_they_are() {
        let args = ["%s|", "$(echo a)", "; exit 1", "-n"].map(str::to_owned);
        let start = JobStart {
            args: Some(args.to_vec()),
            ..job("printf")
        };
        let printed = run_job(start, JobLimits::DEFAULT).await;
        assert_eq!(printed.as_deref(), Some("$(echo a)|; exit 1|-n|"));
    }

    #[tokio::test]
    async fn a_program_that_is_not_there_prints_nothing() {
        let start = JobStart {
            args: Some(vec![]),
            ..job("/no/such/program")
        };
        assert_eq!(run_job(start, JobLimits::DEFAULT).await, None);
    }

    #[tokio::test]
    async fn a_program_past_its_time_is_killed() {
        let start = JobStart {
            args: Some(vec!["60".to_owned()]),
            ..job("sleep")
        };
        let limits = JobLimits {
            timeout: Duration::from_millis(100),
            ..JobLimits::DEFAULT
        };
        assert_eq!(timeout(GUARD, run_job(start, limits)).await, Ok(None));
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

    #[tokio::test]
    async fn a_run_that_hangs_is_killed_with_its_group() {
        let dir = tempfile::tempdir().unwrap();
        let path = fifo(dir.path());
        let held = reading_end(&path).into();
        let limits = JobLimits {
            timeout: Duration::from_secs(1),
            ..JobLimits::DEFAULT
        };
        let command = "exec 3>\"$HELD\"; sleep 30 & echo up; wait";
        let output = run_with(command, &[("HELD", path.to_str().unwrap())], limits).await;
        assert_eq!(output.as_deref(), Some("up"), "the fifo is held");
        assert_closed(held).await;
    }

    /// A run of a command that forks a process which keeps `fifo` open,
    /// says `up` on it and sleeps.
    fn holding(fifo: &Path) -> JobStart {
        JobStart {
            env: vec![("HELD".to_owned(), fifo.to_str().unwrap().to_owned())],
            ..job("exec 3>\"$HELD\"; (echo up >&3; exec sleep 30) & wait")
        }
    }

    /// Opens `fifo` and waits for the run of [`holding`] to say `up` on it.
    /// Past `guard` it releases its blocked reader and panics.
    async fn when_up(fifo: PathBuf, guard: Duration) -> std::fs::File {
        let path = fifo.clone();
        let mut reader = spawn_blocking(move || {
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
        when_up(fifo(dir.path()), Duration::from_millis(50)).await;
    }

    /// Waits for every writer of `held` to be gone.
    async fn assert_closed(mut held: std::fs::File) {
        let closed = spawn_blocking(move || held.read_to_end(&mut Vec::new()));
        timeout(GUARD, closed)
            .await
            .expect("every process of the run's group is gone")
            .unwrap()
            .unwrap();
    }

    #[tokio::test]
    async fn a_run_dropped_midway_has_its_group_killed() {
        let dir = tempfile::tempdir().unwrap();
        let fifo = fifo(dir.path());
        let run = tokio::spawn(run_job(holding(&fifo), JobLimits::DEFAULT));
        let held = when_up(fifo, GUARD).await;
        run.abort();
        assert!(run.await.unwrap_err().is_cancelled());
        assert_closed(held).await;
    }

    #[tokio::test]
    async fn stopping_the_runs_waits_until_each_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let fifo = fifo(dir.path());
        let (stop, runs) = runs();
        let run = tokio::spawn(runs.run(holding(&fifo), JobLimits::DEFAULT));
        let held = when_up(fifo, GUARD).await;
        assert!(stop.stop_by(Instant::now() + GUARD).await, "the run ended");
        assert_eq!(run.await.unwrap(), Err(Stopped));
        assert_closed(held).await;
    }

    #[tokio::test]
    async fn a_run_stopped_before_it_starts_never_starts() {
        let start = job("true\0");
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
    async fn a_command_runs_in_the_first_directory_that_can_be_used() {
        let (dir, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (dir, home) = (dir.path(), home.path());
        let gone = &dir.join("gone");
        for (asked, home, used) in [
            (Some(dir), Some(home), dir),
            (Some(gone), Some(home), home),
            (None, Some(home), home),
            (Some(gone), Some(gone), Path::new("/")),
        ] {
            let start = JobStart {
                dir: asked.map(Path::to_owned),
                home: home.map(Path::to_owned),
                env: vec![("PWD".to_owned(), "/stale".to_owned())],
                ..job("[ . -ef \"$PWD\" ] && printenv PWD")
            };
            let printed = timeout(GUARD, run_job(start, JobLimits::DEFAULT)).await;
            assert_eq!(printed.unwrap().as_deref(), used.to_str(), "{asked:?}");
        }
    }

    #[tokio::test]
    async fn the_environment_reaches_the_command() {
        let output = run_with("echo \"$FLUMMUX\"", &[("FLUMMUX", "x")], JobLimits::DEFAULT).await;
        assert_eq!(output.as_deref(), Some("x"));
    }
}
