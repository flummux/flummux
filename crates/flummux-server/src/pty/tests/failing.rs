//! What happens to a pane's process when its terminal fails. These tests hold
//! the PTY master open to the end, as a pane's foreground probe does, so no
//! hang-up ever comes from the kernel.

use super::*;

/// A shell that outlives a hang-up but whose job does not, so it ends with
/// status 7 only if its whole group is hung up. The job prints once the trap
/// is set and its own is reset.
const HUNG_UP_AS_A_GROUP: &str = "trap : HUP; { printf R; exec sleep 1000; } & wait; wait; exit 7";
/// A process that ignores a hang-up, and prints once it does.
const IGNORES_HANG_UP: &str = "trap '' HUP; printf R; exec sleep 1000";

/// A reader whose first read goes to a PTY and whose later reads fail.
struct FailsAfterOutput {
    reader: PtyReader,
    has_read: bool,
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

/// Runs `script` on a PTY. Returns its process, its output, and what holds
/// the master open besides.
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
    hangup: oneshot::Receiver<()>,
) -> mpsc::Receiver<PaneEvent> {
    let (events, rx) = mpsc::channel(64);
    tokio::spawn(read_task(PANE, reader, child, events, hangup));
    rx
}

/// Runs `script` in a pane whose reads fail once one has succeeded. Returns
/// the pane's events, what hangs up its reader, and what holds the master.
fn failing_reads(
    script: &str,
) -> (
    mpsc::Receiver<PaneEvent>,
    oneshot::Sender<()>,
    impl Sized + use<>,
) {
    let (child, reader, held) = on_a_pty(script);
    let (hangup, hangup_rx) = oneshot::channel();
    let reader = FailsAfterOutput {
        reader,
        has_read: false,
    };
    (events_of(reader, child, hangup_rx), hangup, held)
}

/// Starts a read task for `child` whose output has ended, and lets it run
/// until it waits for the process: tests run on one thread, so one yield is
/// enough. Returns the pane's events and what hangs up its reader.
async fn waiting_for(child: Child) -> (mpsc::Receiver<PaneEvent>, oneshot::Sender<()>) {
    let (_, no_chunks) = mpsc::unbounded_channel();
    let (hangup, hangup_rx) = oneshot::channel();
    let rx = events_of(Chunks(no_chunks), child, hangup_rx);
    tokio::task::yield_now().await;
    (rx, hangup)
}

#[tokio::test]
async fn a_read_error_hangs_up_the_process_group() {
    let (mut rx, _hangup, _held) = failing_reads(HUNG_UP_AS_A_GROUP);
    assert_eq!(exit_of(&mut rx).await, PaneExit::Status(7));
}

#[tokio::test]
async fn after_a_read_error_a_process_that_ignores_the_hang_up_runs_until_its_pane_closes() {
    let (mut rx, hangup, _held) = failing_reads(IGNORES_HANG_UP);
    collect(&mut rx, Some("R")).await;

    // From here only the clock and the process can wake the test, and the
    // clock runs on by itself while the process sleeps.
    tokio::time::pause();
    let waited = timeout(TEARDOWN_GRACE * 2, rx.recv()).await;
    assert!(waited.is_err(), "the pane is still open: {waited:?}");
    let closed = Instant::now();
    drop(hangup);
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
