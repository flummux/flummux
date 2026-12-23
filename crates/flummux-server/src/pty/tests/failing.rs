//! What happens to a pane's process when its terminal fails. The tests of what
//! gets a hang-up hold the PTY master open to the end, so that none comes from
//! the kernel. Those of a [`failing_pane`] leave the master to the pane, so
//! that it closes.

use super::*;

/// A shell that outlives a hang-up but whose job does not, so it ends with
/// status 7 only if its whole group is hung up. The job prints once the trap
/// is set and its own is reset.
const HUNG_UP_AS_A_GROUP: &str = "trap : HUP; { printf R; exec sleep 1000; } & wait; wait; exit 7";
/// A process that ignores a hang-up, and prints once it does.
const IGNORES_HANG_UP: &str = "trap '' HUP; printf R; exec sleep 1000";

/// A shell that prints when it is hung up, and then ends with status 7. Its
/// job prints once the trap is set and its own is reset.
const PRINTS_WHEN_HUNG_UP: &str =
    "trap 'printf bye; exit 7' HUP; { printf R; exec sleep 1000; } & wait";
/// A shell that ignores a hang-up and prints until it cannot, and then ends
/// with status 7.
const PRINTS_UNTIL_IT_CANNOT: &str = "trap '' HUP; while printf R; do :; done; exit 7";

/// A reader whose first read goes to a PTY and whose later reads fail.
struct FailsAfterOutput {
    reader: PtyReader,
    has_read: bool,
}

impl FailsAfterOutput {
    fn new(reader: PtyReader) -> Self {
        Self {
            reader,
            has_read: false,
        }
    }
}

impl PaneReader for FailsAfterOutput {
    async fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.has_read {
            return Err(std::io::Error::other("the terminal failed"));
        }
        let read = PaneReader::read(&mut self.reader, buf).await;
        self.has_read = true;
        read
    }
}

/// A writer that holds a PTY's, and whose writes fail.
struct FailsToWrite(PtyWriter);

impl PaneWriter for FailsToWrite {
    fn write(&mut self, _: &[u8]) -> impl Future<Output = Result<usize, String>> + Send {
        std::future::ready(Err("the terminal failed".to_owned()))
    }

    fn resize(&self, size: PtySize) -> Result<(), String> {
        PaneWriter::resize(&self.0, size)
    }
}

/// Runs `script` on a PTY. Returns its process, its output, and its input,
/// which also holds the master open, with a probe.
fn on_a_pty(script: &str) -> (Child, PtyReader, (PtyWriter, ForegroundProbe)) {
    let command = PtyCommand {
        argv: ["/bin/sh", "-c", script].map(OsString::from).to_vec(),
        ..PtyCommand::default()
    };
    let (pty, child) = flummux_pty::spawn(&command, pty_size(SIZE)).expect("spawn succeeds");
    let probe = pty.foreground();
    let (reader, writer) = pty.split();
    (child, reader, (writer, probe))
}

/// Starts a read task on `reader` for the process `child`, and returns its
/// events.
fn events_of<R: PaneReader + 'static>(
    reader: R,
    child: Child,
    hangup: oneshot::Receiver<InputFailed>,
) -> mpsc::Receiver<PaneEvent> {
    let (events, rx) = mpsc::channel(64);
    tokio::spawn(reading(reader, child, events, hangup));
    rx
}

/// Starts a read task for `child` whose output has ended, and lets it run
/// until it waits for the process: tests run on one thread, so one yield is
/// enough. Returns the pane's events and what hangs up its reader.
async fn waiting_for(child: Child) -> (mpsc::Receiver<PaneEvent>, oneshot::Sender<InputFailed>) {
    let (_, no_chunks) = mpsc::unbounded_channel();
    let (hangup, hangup_rx) = oneshot::channel();
    let rx = events_of(Chunks(no_chunks), child, hangup_rx);
    tokio::task::yield_now().await;
    (rx, hangup)
}

/// Runs `script` in a pane, fails a write to it once the script has printed,
/// and returns how its process ended. With `unfed`, what it printed is never
/// fed, so its read task is waiting for that when the write fails.
async fn exit_after_a_write_error(script: &str, unfed: bool) -> PaneExit {
    let (child, reader, _held) = on_a_pty(script);
    let (_, permits) = mpsc::unbounded_channel();
    let (did, _records) = mpsc::unbounded_channel();
    let (handle, _task, hangup) = writer(Gated {
        most: 1,
        permits,
        did,
    });
    let mut rx = events_of(reader, child, hangup);
    let printed = next(&mut rx).await;
    let _unfed = unfed.then_some(printed);
    handle
        .input
        .write(b"x".to_vec())
        .expect("task is listening");
    exit_of(&mut rx).await
}

/// Runs `script` in a pane on the PTY's halves as `failing` changes them,
/// with the pane's own handle, tasks and probe. Returns the handle and the
/// pane's events.
fn failing_pane<R: PaneReader + 'static, W: PaneWriter + 'static>(
    script: &str,
    failing: impl FnOnce(PtyReader, PtyWriter) -> (R, W),
) -> (PaneHandle, mpsc::Receiver<PaneEvent>) {
    let (child, reader, (writer, foreground)) = on_a_pty(script);
    let (mut handle, io) = PaneHandle::starting(SIZE, INPUT_BACKLOG);
    handle.probe = Some(Box::new(PaneProcess {
        foreground,
        pid: child.id(),
    }));
    let (events, rx) = mpsc::channel(64);
    let halves = failing(reader, writer);
    tokio::spawn(start_tasks(PANE, halves, child, io, events));
    (handle, rx)
}

/// Runs `script` in a [`failing_pane`] whose reads fail once one has
/// succeeded.
fn pane_with_failing_reads(script: &str) -> (PaneHandle, mpsc::Receiver<PaneEvent>) {
    failing_pane(script, |reader, writer| {
        (FailsAfterOutput::new(reader), writer)
    })
}

#[tokio::test]
async fn a_read_error_closes_the_terminal() {
    for script in [PRINTS_WHEN_HUNG_UP, PRINTS_UNTIL_IT_CANNOT] {
        let (_handle, mut rx) = pane_with_failing_reads(script);
        assert_eq!(exit_of(&mut rx).await, PaneExit::Status(7), "{script}");
    }
}

#[tokio::test]
async fn a_write_error_closes_the_terminal() {
    for script in [PRINTS_WHEN_HUNG_UP, PRINTS_UNTIL_IT_CANNOT] {
        let (handle, mut rx) =
            failing_pane(script, |reader, writer| (reader, FailsToWrite(writer)));
        collect(&mut rx, Some("R")).await;
        let typed = handle.input.write(b"x".to_vec());
        typed.expect("task is listening");
        assert_eq!(exit_of(&mut rx).await, PaneExit::Status(7), "{script}");
    }
}

#[tokio::test]
async fn a_read_error_hangs_up_the_process_group() {
    let (child, reader, _held) = on_a_pty(HUNG_UP_AS_A_GROUP);
    let (_hangup, hangup_rx) = oneshot::channel();
    let mut rx = events_of(FailsAfterOutput::new(reader), child, hangup_rx);
    assert_eq!(exit_of(&mut rx).await, PaneExit::Status(7));
}

#[tokio::test]
async fn after_a_read_error_a_process_that_ignores_the_hang_up_runs_until_its_pane_closes() {
    let (handle, mut rx) = pane_with_failing_reads(IGNORES_HANG_UP);
    collect(&mut rx, Some("R")).await;

    // From here only the clock and the process can wake the test, and the
    // clock runs on by itself while the process sleeps.
    tokio::time::pause();
    let waited = timeout(TEARDOWN_GRACE * 2, rx.recv()).await;
    assert!(waited.is_err(), "the pane is still open: {waited:?}");
    let typed = handle.input.write(b"x".to_vec());
    assert_eq!(typed, Err(input::Refused::Gone), "nothing takes input");
    let resized = handle.size.send(Size::new(100, 30));
    assert!(resized.is_ok(), "the pane still takes its sizes");
    let closed = Instant::now();
    drop(handle);
    let last = rx.recv().await;
    assert!(closed.elapsed() >= TEARDOWN_GRACE);
    assert!(matches!(
        last,
        Some(PaneEvent::Exited {
            exit: PaneExit::Signal(9),
            ..
        })
    ));
}

#[tokio::test]
async fn a_process_whose_output_has_ended_is_not_hung_up() {
    let mut child = tokio::process::Command::new("/bin/cat")
        .process_group(0)
        .stdin(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .expect("spawn succeeds");
    let stdin = child.stdin.take();
    let (mut rx, _hangup) = waiting_for(child).await;
    drop(stdin);
    assert_eq!(exit_of(&mut rx).await, PaneExit::Status(0));
}

#[tokio::test]
async fn a_write_error_hangs_up_the_process_group() {
    let exit = exit_after_a_write_error(HUNG_UP_AS_A_GROUP, false).await;
    assert_eq!(exit, PaneExit::Status(7));
}

#[tokio::test]
async fn a_write_error_while_output_waits_to_be_fed_hangs_up_the_process_group() {
    let exit = exit_after_a_write_error(HUNG_UP_AS_A_GROUP, true).await;
    assert_eq!(exit, PaneExit::Status(7));
}

#[tokio::test]
async fn a_write_error_ends_a_process_that_ignores_the_hang_up() {
    let exit = exit_after_a_write_error(IGNORES_HANG_UP, false).await;
    assert_eq!(exit, PaneExit::Signal(9));
}

#[tokio::test]
async fn a_write_error_after_the_output_has_ended_hangs_up_the_process_group() {
    let (child, mut reader, _held) = on_a_pty(HUNG_UP_AS_A_GROUP);
    let printed = PaneReader::read(&mut reader, &mut [0; 1]).await;
    assert_eq!(printed.expect("the job prints"), 1);
    let (mut rx, hangup) = waiting_for(child).await;
    hangup.send(InputFailed).expect("the task is waiting");
    assert_eq!(exit_of(&mut rx).await, PaneExit::Status(7));
}
