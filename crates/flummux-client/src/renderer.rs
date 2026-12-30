//! The paint thread: the one writer of the host terminal.
//!
//! Writes to a terminal block while it is not reading, so they happen on their
//! own OS thread and the async loop only ever takes a lock that the thread
//! never holds while writing. The loop's pending work is six slots, never a
//! queue, and one short list. The slots are the unpainted frame, into which
//! newer frames are folded, the latest host modes, the latest title, the
//! latest clipboard text, whether a bell is owed and whether the terminal is
//! to be asked for its colours. Each is a state the terminal only needs the
//! latest of. Desktop notifications are the one exception, since each says
//! something else: the latest [`MAX_NOTIFICATIONS`] are kept. So however long
//! the terminal stalls, the client holds at most two screens of cells, one
//! mode value, one title, one clipboard text, one bell, one query and that
//! many notifications.

use crate::AttachOutcome;
use crate::clipboard::osc52;
use crate::fold::fold;
use crate::notification::notification;
use crate::paint::Painter;
use crossterm::cursor::Show;
use crossterm::queue;
use crossterm::terminal::{EnterAlternateScreen, LeaveAlternateScreen};
use flummux_protocol::{FrameUpdate, MouseReport, NotificationSequence};
use std::any::Any;
use std::collections::VecDeque;
use std::io::{self, Write};
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use tokio::sync::oneshot;

/// The byte that rings the host terminal's bell.
const BEL: u8 = 0x07;

/// How many notifications wait for a terminal that is not reading.
const MAX_NOTIFICATIONS: usize = 8;

/// Asks the host terminal for its foreground and its background (OSC 10 and
/// 11). The answers come among what is typed.
pub(crate) const COLOR_QUERY: &str = "\x1b]10;?\x1b\\\x1b]11;?\x1b\\";

/// The reporting modes the server wants the host terminal to have on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HostModes {
    /// How much of the mouse is reported.
    mouse: MouseReport,
    /// Focus in and out reporting.
    focus_events: bool,
}

/// What the loop and the paint thread share: the work handed to the thread,
/// and how the thread ended.
#[derive(Default)]
struct Slots {
    /// Host modes not yet written; only the latest.
    host_modes: Option<HostModes>,
    /// The terminal title not yet written; only the latest.
    title: Option<String>,
    /// The frame not yet painted, with every later frame folded in.
    frame: Option<FrameUpdate>,
    /// Clipboard text not yet written; only the latest.
    clipboard: Option<String>,
    /// Whether the host terminal is owed a bell: every bell not yet rung
    /// rings once.
    bell: bool,
    /// The escape sequences of the notifications not yet written, oldest
    /// first; at most [`MAX_NOTIFICATIONS`].
    notifications: VecDeque<String>,
    /// How many notifications there have been, which numbers their ids.
    notified: u64,
    /// Whether the next write asks the terminal for its colours. It is no work
    /// by itself: the query waits for some.
    ask_colors: bool,
    /// Set by [`Renderer::close`].
    closing: Option<Closing>,
    /// The write error the thread ended with.
    failure: Option<io::Error>,
    /// Whether the thread has ended.
    ended: bool,
}

impl Slots {
    /// Whether the slots still take work.
    fn open(&self) -> bool {
        self.closing.is_none() && !self.ended
    }

    /// Whether the thread has something to do.
    fn has_work(&self) -> bool {
        self.closing.is_some()
            || self.host_modes.is_some()
            || self.title.is_some()
            || self.frame.is_some()
            || self.clipboard.is_some()
            || self.bell
            || !self.notifications.is_empty()
    }

    /// Whether a close has been asked for and is still
    /// [`CloseWait::Unbounded`].
    fn close_unbounded(&self) -> bool {
        matches!(
            self.closing,
            Some(Closing {
                wait: CloseWait::Unbounded,
                ..
            })
        )
    }
}

/// How long the client waits for the thread to write a close.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CloseWait {
    /// Until the teardown is written: the clipboard text still pending is
    /// written after it.
    Unbounded,
    /// At most the grace of a stop signal or of the end of input: the
    /// clipboard text still pending is never written, since a write cut off
    /// when the grace runs out would leave the terminal inside an unterminated
    /// OSC 52, swallowing what the shell prints next.
    Bounded,
}

/// A close the thread has been asked for.
#[derive(Clone)]
struct Closing {
    /// The line that ends the teardown, if any.
    exit_line: Option<AttachOutcome>,
    /// How long the client waits for it.
    wait: CloseWait,
}

/// The slots and the condition variable that signals changes to them, both
/// work for the thread and the thread's end.
#[derive(Default)]
struct Shared {
    state: Mutex<Slots>,
    wake: Condvar,
    /// Where a test holds the thread between encoding the last clipboard
    /// text and checking whether it may still write it.
    #[cfg(test)]
    encoded_gate: Mutex<Option<test_terminal::Gate>>,
}

impl Shared {
    /// Locks the slots. Nothing panics while holding the lock, but a poisoned
    /// lock still holds consistent slots, so it is recovered.
    fn lock(&self) -> MutexGuard<'_, Slots> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes the slots and wakes everyone waiting on them.
    fn update(&self, change: impl FnOnce(&mut Slots)) {
        change(&mut self.lock());
        self.wake.notify_all();
    }

    /// Holds the thread at the gate a test set in `encoded_gate`, if any.
    #[cfg(test)]
    fn clipboard_encoded(&self) {
        let gate = self
            .encoded_gate
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(gate) = gate {
            gate.hold();
        }
    }

    /// Waits for work and takes it.
    fn next_work(&self) -> Work {
        let slots = self.lock();
        let mut slots = self
            .wake
            .wait_while(slots, |slots| !slots.has_work())
            .unwrap_or_else(PoisonError::into_inner);
        match &slots.closing {
            Some(closing) => Work::Close(closing.clone()),
            None => Work::Paint {
                clipboard: slots.clipboard.take(),
                host_modes: slots.host_modes.take(),
                title: slots.title.take(),
                frame: slots.frame.take(),
                bell: std::mem::take(&mut slots.bell),
                notifications: std::mem::take(&mut slots.notifications),
                ask_colors: std::mem::take(&mut slots.ask_colors),
            },
        }
    }
}

/// One wake's work for the paint thread.
enum Work {
    /// Ask the terminal for its colours, if that is wanted, then write the
    /// clipboard text, if any, then the host modes, if any, then the title, if
    /// any, then paint the frame, if any, then ring the bell if it is owed,
    /// then write the notifications.
    Paint {
        clipboard: Option<String>,
        host_modes: Option<HostModes>,
        title: Option<String>,
        frame: Option<FrameUpdate>,
        bell: bool,
        notifications: VecDeque<String>,
        ask_colors: bool,
    },
    /// Write the teardown, then, for an unbounded close, the clipboard text,
    /// if any, and end.
    Close(Closing),
}

/// Marks the thread as ended when the thread body returns or unwinds.
struct EndGuard {
    shared: Arc<Shared>,
    ended: Option<oneshot::Sender<()>>,
}

impl Drop for EndGuard {
    fn drop(&mut self) {
        self.shared.update(|slots| slots.ended = true);
        if let Some(ended) = self.ended.take() {
            // The renderer may already be gone, and then nobody is waiting.
            let _ = ended.send(());
        }
    }
}

/// Handle to the paint thread, which owns the terminal writer and the
/// [`Painter`].
pub(crate) struct Renderer {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
    ended: Option<oneshot::Receiver<()>>,
    stopped: Option<oneshot::Receiver<()>>,
    entered: Option<oneshot::Receiver<()>>,
    entry_written: bool,
    grace: Duration,
}

impl Renderer {
    /// Starts the paint thread writing to `out`. Its first write enters the
    /// alternate screen. Dropping the renderer waits at most `grace` for the
    /// thread to end.
    pub(crate) fn spawn<W: Write + Send + 'static>(
        out: W,
        grace: Duration,
    ) -> io::Result<Renderer> {
        let shared = Arc::new(Shared::default());
        let (ended_tx, ended_rx) = oneshot::channel();
        let (stopped_tx, stopped_rx) = oneshot::channel();
        let (entered_tx, entered_rx) = oneshot::channel();
        let thread_shared = Arc::clone(&shared);
        let thread = thread::Builder::new()
            .name("flummux-paint".to_owned())
            .spawn(move || {
                let end = EndGuard {
                    shared: thread_shared,
                    ended: Some(ended_tx),
                };
                run(&end.shared, out, entered_tx, stopped_tx);
            })?;
        Ok(Renderer {
            shared,
            thread: Some(thread),
            ended: Some(ended_rx),
            stopped: Some(stopped_rx),
            entered: Some(entered_rx),
            entry_written: false,
            grace,
        })
    }

    /// Puts `update` in the frame slot, folded into the frame not yet painted.
    /// Does nothing once closed.
    pub(crate) fn frame(&self, update: FrameUpdate) {
        self.put(|slots| match &mut slots.frame {
            Some(pending) => fold(pending, update),
            None => slots.frame = Some(update),
        });
    }

    /// Puts the host modes in their slot, replacing a value not yet written.
    /// Does nothing once closed.
    pub(crate) fn host_modes(&self, mouse: MouseReport, focus_events: bool) {
        self.put(|slots| {
            slots.host_modes = Some(HostModes {
                mouse,
                focus_events,
            });
        });
    }

    /// Puts the terminal title in its slot, replacing a title not yet
    /// written. Does nothing once closed.
    pub(crate) fn title(&self, title: String) {
        self.put(|slots| slots.title = Some(title));
    }

    /// Changes the slots if they still take work.
    fn put(&self, change: impl FnOnce(&mut Slots)) {
        self.shared.update(|slots| {
            if slots.open() {
                change(slots);
            }
        });
    }

    /// Puts `text` in the clipboard slot, replacing text not yet written, for
    /// the thread to write to the host terminal's clipboard before the next
    /// frame. Does nothing once closed.
    pub(crate) fn clipboard(&self, text: String) {
        self.put(|slots| slots.clipboard = Some(text));
    }

    /// Has the host terminal ring its bell after the next paint, once however
    /// many bells come before the thread writes. Does nothing once closed.
    pub(crate) fn bell(&self) {
        self.put(|slots| slots.bell = true);
    }

    /// Has the host terminal show a desktop notification after the next
    /// paint. Past [`MAX_NOTIFICATIONS`] not yet written, the oldest is
    /// dropped. Does nothing once closed.
    pub(crate) fn notification(&self, sequence: NotificationSequence, title: &str, text: &str) {
        self.put(|slots| {
            slots.notified += 1;
            let id = format!("flummux-{}-{}", std::process::id(), slots.notified);
            if slots.notifications.len() == MAX_NOTIFICATIONS {
                slots.notifications.pop_front();
            }
            slots
                .notifications
                .push_back(notification(sequence, title, text, &id));
        });
    }

    /// Has the thread ask the host terminal for its colours with its next
    /// write. Does nothing once closed.
    pub(crate) fn ask_colors(&self) {
        self.put(|slots| slots.ask_colors = true);
    }

    /// Drops the frame, host modes, title, bell, notifications and colour
    /// query not yet written and has the thread write the teardown, after any
    /// write it has already started:
    /// every mode off, leave the alternate screen, show the cursor, then
    /// `exit_line` if given. Under [`CloseWait::Unbounded`] the clipboard text
    /// not yet written follows in a write of its own; under
    /// [`CloseWait::Bounded`] it is never written. A second call changes
    /// nothing but this: a bounded one makes an unbounded close bounded, so a
    /// clipboard write not yet started never starts.
    pub(crate) fn close(&self, wait: CloseWait, exit_line: Option<&AttachOutcome>) {
        self.shared.update(|slots| {
            if let Some(closing) = &mut slots.closing {
                if wait == CloseWait::Bounded {
                    closing.wait = CloseWait::Bounded;
                }
                return;
            }
            if slots.ended {
                return;
            }
            slots.closing = Some(Closing {
                exit_line: exit_line.cloned(),
                wait,
            });
            slots.host_modes = None;
            slots.title = None;
            slots.frame = None;
            slots.bell = false;
            slots.notifications.clear();
            slots.ask_colors = false;
        });
    }

    /// Resolves to `true` once the thread has written the alternate-screen
    /// entry, or to `false` if it ended without writing it. Cancel-safe.
    pub(crate) async fn entered(&mut self) -> bool {
        if let Some(entered) = &mut self.entered {
            self.entry_written = entered.await.is_ok();
            self.entered = None;
        }
        self.entry_written
    }

    /// Resolves once the thread has ended: the teardown written, a write
    /// failed, or it panicked. Resolves at once from then on. Cancel-safe.
    pub(crate) async fn ended(&mut self) {
        fired(&mut self.ended).await;
    }

    /// Resolves once the thread has stopped painting: it recorded a write
    /// failure or a panic, or it ended. Unlike [`Renderer::ended`], this does
    /// not wait for the attempt to restore the terminal after a failure,
    /// which can block on a terminal that is not reading. Resolves at once
    /// from then on. Cancel-safe.
    pub(crate) async fn stopped_painting(&mut self) {
        fired(&mut self.stopped).await;
    }

    /// The write error or panic the thread ended with, or an error saying it
    /// stopped unexpectedly if it panicked again while restoring the terminal.
    /// For a thread that stopped painting on its own, which it does only on a
    /// failure.
    pub(crate) fn take_failure(&mut self) -> io::Error {
        self.failure()
            .unwrap_or_else(|| io::Error::other("the paint thread stopped unexpectedly"))
    }

    /// The write error or panic the thread ended with, if it recorded one;
    /// `None` after a clean teardown.
    pub(crate) fn failure(&mut self) -> Option<io::Error> {
        self.shared.lock().failure.take()
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        self.close(CloseWait::Bounded, None);
        let slots = self.shared.lock();
        let (slots, _) = self
            .shared
            .wake
            .wait_timeout_while(slots, self.grace, |slots| !slots.ended)
            .unwrap_or_else(PoisonError::into_inner);
        let ended = slots.ended;
        drop(slots);
        let Some(thread) = self.thread.take() else {
            return;
        };
        if !ended {
            tracing::warn!("leaving the paint thread blocked on the terminal");
            return;
        }
        if let Err(panic) = thread.join() {
            tracing::error!(panic = panic_message(&*panic), "the paint thread panicked");
        }
    }
}

/// Resolves once the thread has sent on `signal` or dropped its sender, and
/// at once from then on. Cancel-safe.
async fn fired(signal: &mut Option<oneshot::Receiver<()>>) {
    if let Some(receiver) = signal {
        // An error means the sender was dropped, which the thread does only
        // when the signal holds too: on ending or unwinding.
        let _ = receiver.await;
        *signal = None;
    }
}

/// The message a panic was raised with, if it was a string.
fn panic_message(payload: &(dyn Any + Send)) -> &str {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("a non-string payload")
}

/// The thread body: serves the slots until closed, and on a write error or a
/// panic records the failure, reports it through `stopped`, and tries once to
/// restore the terminal.
fn run<W: Write>(
    shared: &Shared,
    mut out: W,
    entered: oneshot::Sender<()>,
    stopped: oneshot::Sender<()>,
) {
    let mut painter = Painter::new();
    let mut buf = Vec::new();
    let served = panic::catch_unwind(AssertUnwindSafe(|| {
        serve(shared, &mut painter, &mut buf, &mut out, entered)
    }));
    let failure = match served {
        Ok(Ok(())) => return,
        Ok(Err(failure)) => {
            tracing::warn!(error = %failure, "writing to the terminal failed");
            failure
        }
        Err(panic) => {
            let message = panic_message(&*panic);
            tracing::error!(panic = message, "the paint thread panicked");
            io::Error::other(format!("the paint thread panicked: {message}"))
        }
    };
    shared.update(|slots| slots.failure = Some(failure));
    // The renderer may already be gone, and then nobody is waiting.
    let _ = stopped.send(());
    buf.clear();
    let restored =
        queue_teardown(&mut painter, &mut buf, None).and_then(|()| write_out(&mut out, &mut buf));
    if let Err(e) = restored {
        tracing::warn!(error = %e, "failed to restore the terminal");
    }
}

/// Enters the alternate screen and reports it through `entered`, then
/// renders each wake's work into `buf` and writes it to `out` in one go, until
/// the teardown has been written. A close asked for before the entry is
/// written leaves the screen alone: only its exit line, if any, is written.
fn serve<W: Write>(
    shared: &Shared,
    painter: &mut Painter,
    buf: &mut Vec<u8>,
    out: &mut W,
    entered: oneshot::Sender<()>,
) -> io::Result<()> {
    let closed_first = shared.lock().closing.clone();
    if let Some(closing) = closed_first {
        if let Some(outcome) = &closing.exit_line {
            write!(buf, "{outcome}\r\n")?;
        }
        return write_out(out, buf);
    }
    queue!(buf, EnterAlternateScreen)?;
    write_out(out, buf)?;
    // The renderer may already be gone, and then nobody is waiting.
    let _ = entered.send(());
    loop {
        match shared.next_work() {
            Work::Paint {
                clipboard,
                host_modes,
                title,
                frame,
                bell,
                notifications,
                ask_colors,
            } => {
                if ask_colors {
                    buf.extend_from_slice(COLOR_QUERY.as_bytes());
                }
                if let Some(text) = clipboard {
                    osc52(&text, buf);
                }
                if let Some(modes) = host_modes {
                    painter.set_host_modes(buf, modes.mouse, modes.focus_events)?;
                }
                if let Some(title) = title {
                    painter.set_title(buf, &title)?;
                }
                if let Some(frame) = frame {
                    painter.paint(buf, &frame)?;
                }
                if bell {
                    buf.push(BEL);
                }
                for sequence in notifications {
                    buf.extend_from_slice(sequence.as_bytes());
                }
                write_out(out, buf)?;
                painter.paint_written();
            }
            Work::Close(closing) => {
                queue_teardown(painter, buf, closing.exit_line.as_ref())?;
                write_out(out, buf)?;
                painter.reset_written();
                write_last_clipboard(shared, buf, out);
                return Ok(());
            }
        }
    }
}

/// Writes the clipboard text still pending after the teardown, unless the
/// close is [`CloseWait::Bounded`] by the time the encoded text is about to
/// be written. The check is the last step before the write call: a close made
/// bounded after it cannot stop a write that may already block. The terminal
/// is already restored, so a failure loses only the copy and is logged, not
/// reported.
fn write_last_clipboard<W: Write>(shared: &Shared, buf: &mut Vec<u8>, out: &mut W) {
    let text = {
        let mut slots = shared.lock();
        if !slots.close_unbounded() {
            return;
        }
        slots.clipboard.take()
    };
    let Some(text) = text else {
        return;
    };
    osc52(&text, buf);
    #[cfg(test)]
    shared.clipboard_encoded();
    if !shared.lock().close_unbounded() {
        buf.clear();
        return;
    }
    if let Err(e) = write_out(out, buf) {
        tracing::warn!(error = %e, "writing the clipboard after the teardown failed");
    }
}

/// Renders the teardown into `buf`: every mirrored mode off, leave the
/// alternate screen, show the cursor, then the exit line if given. Raw mode is
/// still on, so the line brings its own carriage return.
fn queue_teardown(
    painter: &mut Painter,
    buf: &mut Vec<u8>,
    exit_line: Option<&AttachOutcome>,
) -> io::Result<()> {
    painter.reset_modes(buf)?;
    queue!(buf, LeaveAlternateScreen, Show)?;
    if let Some(outcome) = exit_line {
        write!(buf, "{outcome}\r\n")?;
    }
    Ok(())
}

/// Writes `buf` to `out` with one `write_all`, flushes, and empties `buf`.
fn write_out<W: Write>(out: &mut W, buf: &mut Vec<u8>) -> io::Result<()> {
    let written = out.write_all(buf).and_then(|()| out.flush());
    buf.clear();
    written
}

/// A terminal writer that tests can block, fail or watch.
#[cfg(test)]
pub(crate) mod test_terminal {
    use std::io::{self, Write};
    use std::sync::{Arc, Mutex, mpsc};
    use tokio::sync::{oneshot, watch};

    /// What a [`TestTerminal`] does when it is written to.
    enum Behaviour {
        /// Takes every write.
        Open,
        /// Blocks write number `at` until the probe releases it, and fails
        /// write number `fails`, if given, with `BrokenPipe`.
        Gated {
            at: usize,
            fails: Option<usize>,
            started: Option<oneshot::Sender<()>>,
            gate: mpsc::Receiver<()>,
        },
        /// Takes `left` more bytes, the last of them in a short write, then
        /// blocks the next write until the probe lets it go, and from then on
        /// takes `then` more bytes the same way, if given, or everything.
        Bounded {
            left: usize,
            then: Option<usize>,
            started: Option<oneshot::Sender<()>>,
            gate: mpsc::Receiver<()>,
        },
        /// Fails write number `at` and every later one with `BrokenPipe`.
        FailsFrom { at: usize },
        /// Panics in every write.
        Panicking,
        /// Panics in write number `at` and takes every other write.
        PanicsAt { at: usize },
    }

    /// A terminal writer for tests, watched and steered through its [`Probe`].
    pub(crate) struct TestTerminal {
        behaviour: Behaviour,
        calls: usize,
        output: Arc<Mutex<Vec<u8>>>,
        completed: watch::Sender<usize>,
    }

    /// The test's side of a [`TestTerminal`].
    pub(crate) struct Probe {
        output: Arc<Mutex<Vec<u8>>>,
        started: Option<oneshot::Receiver<()>>,
        release: Option<mpsc::Sender<()>>,
        completed: watch::Receiver<usize>,
    }

    impl TestTerminal {
        /// A terminal that takes every write.
        pub(crate) fn open() -> (TestTerminal, Probe) {
            TestTerminal::with(|_, _| Behaviour::Open)
        }

        /// A terminal whose first write blocks until [`Probe::release`].
        pub(crate) fn gated() -> (TestTerminal, Probe) {
            TestTerminal::gated_at(0)
        }

        /// A terminal whose `at`th write call (from 0) blocks until
        /// [`Probe::release`].
        pub(crate) fn gated_at(at: usize) -> (TestTerminal, Probe) {
            TestTerminal::with(|started, gate| Behaviour::Gated {
                at,
                fails: None,
                started: Some(started),
                gate,
            })
        }

        /// A terminal whose `at`th write call (from 0) fails with
        /// `BrokenPipe` and whose next one blocks until [`Probe::release`].
        pub(crate) fn failing_at_then_gated(at: usize) -> (TestTerminal, Probe) {
            TestTerminal::with(|started, gate| Behaviour::Gated {
                at: at + 1,
                fails: Some(at),
                started: Some(started),
                gate,
            })
        }

        /// A terminal whose first write blocks until
        /// [`Probe::let_one_write_through`], which then takes `bytes` bytes
        /// in all and blocks again until [`Probe::release`], like one reading
        /// too slowly.
        pub(crate) fn held_then_bounded(bytes: usize) -> (TestTerminal, Probe) {
            TestTerminal::with(|started, gate| Behaviour::Bounded {
                left: 0,
                then: Some(bytes),
                started: Some(started),
                gate,
            })
        }

        /// A terminal whose every write fails with `BrokenPipe`.
        pub(crate) fn failing() -> (TestTerminal, Probe) {
            TestTerminal::failing_from(0)
        }

        /// A terminal whose `at`th write call (from 0) and every later one
        /// fail with `BrokenPipe`.
        pub(crate) fn failing_from(at: usize) -> (TestTerminal, Probe) {
            TestTerminal::with(|_, _| Behaviour::FailsFrom { at })
        }

        /// A terminal whose every write panics.
        pub(crate) fn panicking() -> (TestTerminal, Probe) {
            TestTerminal::with(|_, _| Behaviour::Panicking)
        }

        /// A terminal whose `at`th write call (from 0) panics and whose
        /// other writes are taken.
        pub(crate) fn panicking_at(at: usize) -> (TestTerminal, Probe) {
            TestTerminal::with(|_, _| Behaviour::PanicsAt { at })
        }

        fn with(
            behaviour: impl FnOnce(oneshot::Sender<()>, mpsc::Receiver<()>) -> Behaviour,
        ) -> (TestTerminal, Probe) {
            let output = Arc::new(Mutex::new(Vec::new()));
            let (started_tx, started_rx) = oneshot::channel();
            let (release_tx, release_rx) = mpsc::channel();
            let (completed_tx, completed_rx) = watch::channel(0);
            let terminal = TestTerminal {
                behaviour: behaviour(started_tx, release_rx),
                calls: 0,
                output: Arc::clone(&output),
                completed: completed_tx,
            };
            let probe = Probe {
                output,
                started: Some(started_rx),
                release: Some(release_tx),
                completed: completed_rx,
            };
            (terminal, probe)
        }
    }

    /// A point outside any write where the paint thread waits for the test.
    pub(crate) struct Gate {
        reached: oneshot::Sender<()>,
        release: mpsc::Receiver<()>,
    }

    impl Gate {
        /// A gate, a receiver that resolves once the thread reaches it, and
        /// a sender whose message or drop lets the thread go on.
        pub(crate) fn new() -> (Gate, oneshot::Receiver<()>, mpsc::Sender<()>) {
            let (reached, reached_rx) = oneshot::channel();
            let (release_tx, release) = mpsc::channel();
            (Gate { reached, release }, reached_rx, release_tx)
        }

        /// Reports that the thread reached the gate and waits to be let go.
        pub(crate) fn hold(self) {
            wait_at(&mut Some(self.reached), &self.release);
        }
    }

    /// Reports through `started` that a write is blocked, once, and blocks
    /// it until the probe releases it: by a message or by the probe's sender
    /// going away; either way the write goes on.
    fn wait_at(started: &mut Option<oneshot::Sender<()>>, gate: &mpsc::Receiver<()>) {
        if let Some(started) = started.take() {
            let _ = started.send(());
        }
        let _ = gate.recv();
    }

    impl Write for TestTerminal {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let call = self.calls;
            self.calls += 1;
            let mut buf = buf;
            match &mut self.behaviour {
                Behaviour::Open => {}
                Behaviour::Bounded {
                    left,
                    then,
                    started,
                    gate,
                } => {
                    if *left == 0 {
                        wait_at(started, gate);
                        *left = then.take().unwrap_or(usize::MAX);
                    }
                    buf = &buf[..buf.len().min(*left)];
                    *left -= buf.len();
                }
                Behaviour::Gated {
                    at,
                    fails,
                    started,
                    gate,
                } => {
                    if *fails == Some(call) {
                        return Err(io::ErrorKind::BrokenPipe.into());
                    }
                    if call == *at {
                        wait_at(started, gate);
                    }
                }
                Behaviour::FailsFrom { at } => {
                    if call >= *at {
                        return Err(io::ErrorKind::BrokenPipe.into());
                    }
                }
                Behaviour::Panicking => panic!("the test terminal panics on write"),
                Behaviour::PanicsAt { at } => {
                    assert_ne!(call, *at, "the test terminal panics on this write");
                }
            }
            self.output.lock().unwrap().extend_from_slice(buf);
            self.completed.send_modify(|n| *n += 1);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Probe {
        /// Resolves once the gated write has started.
        pub(crate) async fn blocked(&mut self) {
            let started = self.started.take().expect("blocked() is awaited once");
            started.await.expect("the gated write started");
        }

        /// Lets the gated write finish.
        pub(crate) fn release(&mut self) {
            drop(self.release.take());
        }

        /// Lets one blocked write go on, keeping the gate for the next.
        pub(crate) fn let_one_write_through(&self) {
            if let Some(release) = &self.release {
                release.send(()).expect("the writer is still gated");
            }
        }

        /// Resolves once `n` write calls have completed.
        pub(crate) async fn written(&mut self, n: usize) {
            self.completed
                .wait_for(|&done| done >= n)
                .await
                .expect("the writer completed the writes");
        }

        /// Everything written so far.
        pub(crate) fn output(&self) -> String {
            String::from_utf8_lossy(&self.output.lock().unwrap()).into_owned()
        }

        /// Resolves once the writer has been dropped.
        pub(crate) async fn released_writer(&mut self) {
            while self.completed.changed().await.is_ok() {}
        }

        /// Whether the writer has been dropped.
        pub(crate) fn writer_dropped(&self) -> bool {
            self.completed.has_changed().is_err()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_terminal::{Probe, TestTerminal};
    use super::*;
    use crate::AttachOutcome;
    use flummux_protocol::{
        Cell, CellRun, Cursor, CursorStyle, FrameUpdate, MouseReport, NotificationSequence, Size,
        TermModes,
    };
    use std::io;
    use std::time::Duration;

    fn frame(full: bool, row: u16, col: u16, text: &str) -> FrameUpdate {
        FrameUpdate {
            size: Size::new(80, 24),
            full,
            runs: vec![CellRun {
                row,
                col,
                cells: text
                    .chars()
                    .map(|ch| Cell {
                        ch,
                        ..Cell::blank()
                    })
                    .collect(),
            }],
            cursor: Cursor {
                row: 0,
                col: 0,
                visible: true,
                style: CursorStyle::default(),
            },
            modes: TermModes::default(),
        }
    }

    fn full_frame(text: &str) -> FrameUpdate {
        frame(true, 0, 0, text)
    }

    fn delta(row: u16, col: u16, text: &str) -> FrameUpdate {
        frame(false, row, col, text)
    }

    fn detached() -> AttachOutcome {
        AttachOutcome::Detached {
            session: "0".to_owned(),
        }
    }

    const MOUSE_ON: &str = "\x1b[?1000h\x1b[?1002h\x1b[?1006h";
    const TEARDOWN_END: &str = "\x1b[?1049l\x1b[?25h[detached (from session 0)]\r\n";

    /// Long enough that a test never sees it run out.
    const GRACE: Duration = Duration::from_secs(10);

    fn spawn((out, probe): (TestTerminal, Probe)) -> (Renderer, Probe) {
        (Renderer::spawn(out, GRACE).unwrap(), probe)
    }

    /// A renderer whose thread is stuck writing the alternate-screen entry.
    async fn blocked() -> (Renderer, Probe) {
        let (r, mut probe) = spawn(TestTerminal::gated());
        probe.blocked().await;
        (r, probe)
    }

    /// Puts `one`, then `two`, in a slot with `put` while the writer is
    /// blocked, then the frame `x`, and returns all that is written by the
    /// time the client has closed.
    async fn two_then_a_frame_written(put: fn(&Renderer, String)) -> String {
        let (mut r, mut probe) = blocked().await;
        put(&r, "one".to_owned());
        put(&r, "two".to_owned());
        r.frame(full_frame("x"));
        release_one_wake(&mut probe).await;
        closed(&mut r, &mut probe, None).await
    }

    /// Unblocks the writer and waits for the one wake that follows.
    async fn release_one_wake(probe: &mut Probe) {
        probe.release();
        probe.written(2).await;
    }

    /// Unblocks the writer for one wake, checks that the wake wrote
    /// `written` after the alternate-screen entry, then closes.
    async fn assert_one_wake_writes(r: &mut Renderer, probe: &mut Probe, written: &str) {
        release_one_wake(probe).await;
        assert_eq!(probe.output(), format!("\x1b[?1049h{written}"));
        closed(r, probe, None).await;
    }

    /// Closes, unblocks the writer, and returns all it was given.
    async fn closed(
        r: &mut Renderer,
        probe: &mut Probe,
        exit_line: Option<&AttachOutcome>,
    ) -> String {
        r.close(CloseWait::Unbounded, exit_line);
        probe.release();
        r.ended().await;
        probe.output()
    }

    /// All that is written when `ask` comes while the writer is blocked and the
    /// client closes before it goes on.
    async fn closed_before_writing(ask: fn(&Renderer)) -> String {
        let (mut r, mut probe) = blocked().await;
        ask(&r);
        closed(&mut r, &mut probe, Some(&detached())).await
    }

    /// Checks that a thread writing to `terminal` ends with a failure of
    /// `kind`, and that the renderer then takes no more work and joins it.
    async fn assert_ends_with(terminal: (TestTerminal, Probe), kind: io::ErrorKind) {
        let (mut r, probe) = spawn(terminal);
        r.ended().await;
        let failure = r.take_failure();
        assert_eq!(failure.kind(), kind, "{failure}");
        r.frame(full_frame("a"));
        r.host_modes(MouseReport::Drag, true);
        r.ended().await;
        drop(r);
        assert!(probe.writer_dropped());
    }

    #[tokio::test]
    async fn frames_sent_while_the_writer_is_blocked_collapse_to_the_latest() {
        let (mut r, mut probe) = blocked().await;
        r.frame(full_frame("a"));
        r.frame(delta(0, 1, "b"));
        r.frame(delta(0, 2, "c"));
        release_one_wake(&mut probe).await;
        let out = closed(&mut r, &mut probe, None).await;
        assert_eq!(out.matches("\x1b[?2026h").count(), 1, "{out:?}");
        for cell in ["\x1b[1;1Ha", "\x1b[1;2Hb", "\x1b[1;3Hc"] {
            assert!(out.contains(cell), "{cell:?} missing in {out:?}");
        }
    }

    fn notify(r: &Renderer, text: &str) {
        r.notification(NotificationSequence::Osc9, "t", text);
    }

    #[tokio::test]
    async fn notifications_sent_while_the_writer_is_blocked_are_all_written_after_the_frame() {
        let out = two_then_a_frame_written(|r, text| notify(r, &text)).await;
        let painted = out.find("\x1b[?2026l");
        let first = out.find("\x1b]9;t: one\x1b\\");
        let second = out.find("\x1b]9;t: two\x1b\\");
        assert!(painted.is_some() && first > painted, "{out:?}");
        assert!(second > first, "{out:?}");
    }

    #[tokio::test]
    async fn a_blocked_writer_holds_the_latest_notifications_only() {
        let (mut r, mut probe) = blocked().await;
        for n in 0..=MAX_NOTIFICATIONS {
            notify(&r, &n.to_string());
        }
        let written = (1..=MAX_NOTIFICATIONS).map(|n| format!("\x1b]9;t: {n}\x1b\\"));
        let written = written.collect::<Vec<_>>().concat();
        assert_one_wake_writes(&mut r, &mut probe, &written).await;
    }

    #[tokio::test]
    async fn each_osc_99_notification_has_an_id_of_its_own() {
        let (mut r, mut probe) = blocked().await;
        r.notification(NotificationSequence::Osc99, "t", "one");
        release_one_wake(&mut probe).await;
        r.notification(NotificationSequence::Osc99, "t", "two");
        probe.written(3).await;
        let out = closed(&mut r, &mut probe, None).await;
        let ids: Vec<_> = out
            .split("\x1b]99;i=")
            .skip(1)
            .filter_map(|part| part.split(':').next())
            .collect();
        assert_eq!(ids.len(), 4, "{out:?}");
        assert_eq!(ids[0], ids[1]);
        assert_eq!(ids[2], ids[3]);
        assert_ne!(ids[0], ids[2]);
    }

    #[tokio::test]
    async fn a_notification_pending_at_close_is_not_written() {
        let out = closed_before_writing(|r| notify(r, "late")).await;
        assert!(!out.contains("late"), "{out:?}");
    }

    #[tokio::test]
    async fn bells_ring_the_host_once_when_coalesced() {
        let (mut r, mut probe) = blocked().await;
        r.frame(full_frame("a"));
        r.bell();
        r.bell();
        release_one_wake(&mut probe).await;
        let out = closed(&mut r, &mut probe, None).await;
        assert_eq!(out.matches('\x07').count(), 1, "{out:?}");
        let synced = out.find("\x1b[?2026l").expect("the frame was painted");
        assert!(out.find('\x07') > Some(synced), "{out:?}");
    }

    #[tokio::test]
    async fn a_bell_without_a_frame_still_rings() {
        let (mut r, mut probe) = blocked().await;
        r.bell();
        assert_one_wake_writes(&mut r, &mut probe, "\x07").await;
    }

    #[tokio::test]
    async fn a_bell_pending_at_close_is_not_rung() {
        let out = closed_before_writing(Renderer::bell).await;
        assert!(!out.contains('\x07'), "{out:?}");
    }

    #[tokio::test]
    async fn the_colour_query_goes_out_once_with_the_next_paint_and_before_the_frame() {
        let (mut r, mut probe) = blocked().await;
        r.ask_colors();
        r.frame(full_frame("x"));
        release_one_wake(&mut probe).await;
        r.frame(delta(0, 1, "y"));
        probe.written(3).await;
        let out = closed(&mut r, &mut probe, None).await;
        assert_eq!(out.matches(COLOR_QUERY).count(), 1, "{out:?}");
        assert!(out.find(COLOR_QUERY) < out.find("\x1b[1;1Hx"), "{out:?}");
    }

    #[tokio::test]
    async fn a_colour_query_not_yet_written_when_the_client_closes_is_dropped() {
        let out = closed_before_writing(Renderer::ask_colors).await;
        assert!(!out.contains(COLOR_QUERY), "{out:?}");
    }

    #[tokio::test]
    async fn a_mode_switch_between_two_frames_is_written_once_and_both_are_painted() {
        let (mut r, mut probe) = blocked().await;
        r.frame(full_frame("a"));
        r.host_modes(MouseReport::Drag, false);
        r.frame(delta(0, 1, "b"));
        release_one_wake(&mut probe).await;
        let out = closed(&mut r, &mut probe, None).await;
        let mouse_on = out.find(MOUSE_ON).expect("mode switch lost");
        assert_eq!(out.matches("\x1b[?1000h").count(), 1, "{out:?}");
        assert!(mouse_on < out.find("\x1b[?2026h").unwrap(), "{out:?}");
        assert!(
            out.contains("\x1b[1;1Ha") && out.contains("\x1b[1;2Hb"),
            "{out:?}"
        );
    }

    #[tokio::test]
    async fn many_host_mode_changes_while_blocked_leave_one_pending_value() {
        let (mut r, mut probe) = blocked().await;
        let levels = [
            MouseReport::Off,
            MouseReport::Click,
            MouseReport::Drag,
            MouseReport::Motion,
        ];
        for (i, mouse) in levels.into_iter().cycle().take(1004).enumerate() {
            r.host_modes(mouse, i % 3 == 0);
        }
        let last = HostModes {
            mouse: MouseReport::Motion,
            focus_events: false,
        };
        assert_eq!(r.shared.lock().host_modes, Some(last));
        let modes = format!("{MOUSE_ON}\x1b[?1003h");
        assert_one_wake_writes(&mut r, &mut probe, &modes).await;
    }

    #[tokio::test]
    async fn titles_sent_while_the_writer_is_blocked_collapse_to_the_latest() {
        let out = two_then_a_frame_written(Renderer::title).await;
        assert!(!out.contains("one"), "{out:?}");
        let title = out.find("\x1b]0;two\x07").expect("title lost");
        assert!(title < out.find("\x1b[?2026h").unwrap(), "{out:?}");
        assert_eq!(out.matches("\x1b[22;0t").count(), 1, "{out:?}");
    }

    #[tokio::test]
    async fn a_title_not_yet_written_when_the_client_closes_is_dropped() {
        let (mut r, mut probe) = blocked().await;
        r.title("late".into());
        let out = closed(&mut r, &mut probe, Some(&detached())).await;
        assert!(!out.contains("late"), "{out:?}");
        assert!(!out.contains("\x1b[22;0t"), "{out:?}");
        assert!(!out.contains("\x1b[23;0t"), "{out:?}");
        r.title("after".into());
        assert_eq!(r.shared.lock().title, None, "nothing is taken once closed");
    }

    #[tokio::test]
    async fn a_teardown_whose_write_failed_still_restores_the_title() {
        let (mut r, mut probe) = spawn(TestTerminal::failing_at_then_gated(2));
        r.title("t".into());
        probe.written(2).await;
        r.close(CloseWait::Unbounded, Some(&detached()));
        probe.blocked().await;
        probe.release();
        r.ended().await;
        assert_eq!(r.take_failure().kind(), io::ErrorKind::BrokenPipe);
        let out = probe.output();
        assert!(out.contains("\x1b]0;t\x07"), "{out:?}");
        assert_eq!(out.matches("\x1b[23;0t").count(), 1, "{out:?}");
    }

    /// All that is written by the time the thread, one of whose writes failed,
    /// has tried once to restore the terminal.
    async fn restored_after_a_failure(r: &mut Renderer, probe: &mut Probe) -> String {
        probe.blocked().await;
        probe.release();
        r.ended().await;
        probe.output()
    }

    #[tokio::test]
    async fn the_hosts_wrapping_is_restored_once_and_only_after_a_written_save() {
        const RESTORE: &str = "\x1b[?7r";
        let (mut r, mut probe) = spawn(TestTerminal::open());
        r.frame(full_frame("x"));
        probe.written(2).await;
        let out = closed(&mut r, &mut probe, None).await;
        assert_eq!(out.matches(RESTORE).count(), 1, "{out:?}");

        let (mut r, mut probe) = spawn(TestTerminal::failing_at_then_gated(1));
        r.frame(full_frame("x"));
        let out = restored_after_a_failure(&mut r, &mut probe).await;
        assert!(out.contains("\x1b[?7h"), "the paint failed: {out:?}");
        assert!(!out.contains(RESTORE), "the paint failed: {out:?}");

        let (mut r, mut probe) = spawn(TestTerminal::failing_at_then_gated(2));
        r.frame(full_frame("x"));
        probe.written(2).await;
        r.close(CloseWait::Unbounded, Some(&detached()));
        let out = restored_after_a_failure(&mut r, &mut probe).await;
        assert!(!out.contains(RESTORE), "the teardown failed: {out:?}");
    }

    #[tokio::test]
    async fn mouse_reporting_is_off_after_close_whatever_was_pending() {
        let (mut r, mut probe) = blocked().await;
        r.host_modes(MouseReport::Drag, true);
        let pending = closed(&mut r, &mut probe, Some(&detached())).await;
        assert!(!pending.contains("\x1b[?1000h"), "{pending:?}");

        let (mut r, mut probe) = spawn(TestTerminal::gated_at(1));
        r.host_modes(MouseReport::Drag, true);
        probe.blocked().await;
        let being_written = closed(&mut r, &mut probe, Some(&detached())).await;
        let on = being_written.find("\x1b[?1000h").expect("mouse on written");
        let off = being_written
            .rfind("\x1b[?1000l")
            .expect("mouse off written");
        assert!(on < off, "{being_written:?}");

        for out in [pending, being_written] {
            assert!(out.starts_with("\x1b[?1049h"), "{out:?}");
            assert!(out.ends_with(TEARDOWN_END), "{out:?}");
        }
    }

    #[tokio::test]
    async fn an_open_terminal_gets_the_frame_and_then_the_teardown_once() {
        let (mut r, mut probe) = spawn(TestTerminal::open());
        r.frame(full_frame("hi"));
        probe.written(2).await;
        r.close(CloseWait::Unbounded, Some(&detached()));
        let out = closed(&mut r, &mut probe, None).await;
        assert!(out.contains("\x1b[1;1Hhi"), "{out:?}");
        assert!(out.ends_with(TEARDOWN_END), "{out:?}");
        assert_eq!(out.matches("\x1b[?1049l").count(), 1, "{out:?}");
    }

    #[tokio::test]
    async fn entered_reports_whether_the_alternate_screen_entry_was_written() {
        let (mut r, mut probe) = spawn(TestTerminal::gated());
        probe.blocked().await;
        {
            let mut entered = std::pin::pin!(r.entered());
            tokio::select! {
                biased;
                _ = &mut entered => panic!("entered before the entry was written"),
                () = std::future::ready(()) => {}
            }
            probe.release();
            assert!(entered.await);
        }
        assert!(r.entered().await);

        let (mut r, _probe) = spawn(TestTerminal::failing());
        assert!(!r.entered().await);
        assert!(!r.entered().await);
    }

    #[tokio::test]
    async fn a_failing_writer_ends_the_thread_and_reports_the_error() {
        assert_ends_with(TestTerminal::failing(), io::ErrorKind::BrokenPipe).await;
    }

    #[tokio::test]
    async fn a_panicking_writer_ends_the_thread_and_is_reported() {
        assert_ends_with(TestTerminal::panicking(), io::ErrorKind::Other).await;
    }

    #[tokio::test]
    async fn a_panic_while_painting_still_restores_the_terminal() {
        let (mut r, mut probe) = spawn(TestTerminal::panicking_at(2));
        r.host_modes(MouseReport::Drag, true);
        probe.written(2).await;
        r.frame(full_frame("a"));
        r.ended().await;
        let failure = r.take_failure();
        assert!(failure.to_string().contains("panicked"), "{failure}");
        let out = probe.output();
        let on = out.find("\x1b[?1000h").expect("mouse on written");
        let off = out.rfind("\x1b[?1000l").expect("mouse off written");
        assert!(on < off, "{out:?}");
        assert!(out.ends_with("\x1b[?1049l\x1b[?25h"), "{out:?}");
        drop(r);
        assert!(probe.writer_dropped());
    }

    #[tokio::test]
    async fn a_failure_is_reported_before_the_restore_write_finishes() {
        let (mut r, mut probe) = spawn(TestTerminal::failing_at_then_gated(1));
        r.frame(full_frame("a"));
        r.stopped_painting().await;
        probe.blocked().await;
        assert_eq!(r.take_failure().kind(), io::ErrorKind::BrokenPipe);
        probe.release();
        r.ended().await;
        r.stopped_painting().await;
        assert!(probe.output().ends_with("\x1b[?1049l\x1b[?25h"));
    }

    /// What `serve` writes when the renderer was closed with `exit_line`
    /// before the thread wrote anything, and whether it reported an entry.
    fn served_after_an_early_close(exit_line: Option<AttachOutcome>) -> (String, bool) {
        let shared = Shared::default();
        shared.update(|slots| {
            slots.closing = Some(Closing {
                exit_line,
                wait: CloseWait::Unbounded,
            });
        });
        let (entered, mut was_entered) = oneshot::channel();
        let mut out = Vec::new();
        serve(
            &shared,
            &mut Painter::new(),
            &mut Vec::new(),
            &mut out,
            entered,
        )
        .expect("writing to a vector succeeds");
        let written = String::from_utf8(out).expect("the output is text");
        (written, was_entered.try_recv().is_ok())
    }

    #[test]
    fn a_close_before_the_entry_leaves_the_screen_alone() {
        assert_eq!(served_after_an_early_close(None), (String::new(), false));
        let session = "work".to_owned();
        let detached = AttachOutcome::Detached { session };
        let (written, entered) = served_after_an_early_close(Some(detached));
        assert!(
            written.contains("[detached (from session work)]"),
            "{written:?}"
        );
        assert!(!written.contains("\x1b[?1049"), "{written:?}");
        assert!(!entered);
    }

    /// Drops a renderer with no grace while its thread is stuck writing the
    /// alternate-screen entry, after `pending` has given it work, and
    /// returns the probe with the write still blocked.
    async fn dropped_while_blocked(pending: impl FnOnce(&Renderer)) -> Probe {
        let (out, mut probe) = TestTerminal::gated();
        let r = Renderer::spawn(out, Duration::ZERO).unwrap();
        probe.blocked().await;
        pending(&r);
        drop(r);
        probe
    }

    #[tokio::test]
    async fn drop_leaves_a_thread_blocked_past_the_grace() {
        let mut probe = dropped_while_blocked(|_| {}).await;
        assert!(!probe.writer_dropped());
        probe.release();
        probe.released_writer().await;
    }

    #[tokio::test]
    async fn only_the_latest_clipboard_is_written_before_the_frame() {
        let out = two_then_a_frame_written(Renderer::clipboard).await;
        assert_eq!(out.matches("\x1b]52;c;dHdv\x07").count(), 1, "{out:?}");
        assert!(!out.contains("b25l"), "{out:?}");
        let clipboard = out.find("\x1b]52").expect("clipboard written");
        assert!(clipboard < out.find("\x1b[?2026h").unwrap(), "{out:?}");
        assert!(out.contains("\x1b[1;1Hx"), "{out:?}");
    }

    #[tokio::test]
    async fn a_clipboard_alone_is_written() {
        let (mut r, mut probe) = blocked().await;
        r.clipboard("hi".to_owned());
        assert_one_wake_writes(&mut r, &mut probe, "\x1b]52;c;aGk=\x07").await;
    }

    #[tokio::test]
    async fn a_close_writes_a_pending_clipboard_after_the_teardown() {
        let (mut r, mut probe) = blocked().await;
        r.clipboard("x".to_owned());
        let out = closed(&mut r, &mut probe, Some(&detached())).await;
        assert!(
            out.ends_with(&format!("{TEARDOWN_END}\x1b]52;c;eA==\x07")),
            "{out:?}"
        );
        assert_eq!(out.matches("\x1b]52").count(), 1, "{out:?}");
        r.clipboard("y".to_owned());
        assert!(
            r.shared.lock().clipboard.is_none(),
            "nothing is taken once closed"
        );
    }

    #[tokio::test]
    async fn a_slow_terminal_gets_the_teardown_before_a_pending_clipboard() {
        let mut teardown = Vec::new();
        queue_teardown(&mut Painter::new(), &mut teardown, Some(&detached())).unwrap();
        let entry_and_teardown = "\x1b[?1049h".len() + teardown.len();
        let (mut r, mut probe) = spawn(TestTerminal::held_then_bounded(entry_and_teardown));
        probe.blocked().await;
        r.clipboard("x".repeat(64 * 1024));
        r.close(CloseWait::Unbounded, Some(&detached()));
        probe.let_one_write_through();
        probe.written(2).await;
        let taken = probe.output();
        assert!(taken.contains(TEARDOWN_END), "{taken:?}");
        assert!(!taken.contains("\x1b]52"), "{taken:?}");
        probe.release();
        r.ended().await;
        let out = probe.output();
        assert!(
            out.ends_with("eHh4eA==\x07"),
            "{:?}",
            &out[out.len() - 32..]
        );
    }

    /// Puts a clipboard text while the writer is blocked, closes with
    /// `first` and then `second`, and returns all that is written by the time
    /// the thread ends, the renderer still alive.
    async fn written_after_two_closes(first: CloseWait, second: CloseWait) -> String {
        let (mut r, mut probe) = blocked().await;
        r.clipboard("x".to_owned());
        r.close(first, Some(&detached()));
        r.close(second, None);
        probe.release();
        r.ended().await;
        probe.output()
    }

    #[tokio::test]
    async fn a_bounded_close_never_starts_a_pending_clipboard() {
        for (first, second) in [
            (CloseWait::Bounded, CloseWait::Unbounded),
            (CloseWait::Unbounded, CloseWait::Bounded),
        ] {
            let out = written_after_two_closes(first, second).await;
            assert!(
                out.ends_with(TEARDOWN_END),
                "{first:?}, {second:?}: {out:?}"
            );
            assert!(!out.contains("\x1b]52"), "{first:?}, {second:?}: {out:?}");
        }
    }

    #[tokio::test]
    async fn a_close_made_bounded_while_the_last_clipboard_is_encoded_writes_none_of_it() {
        let (mut r, mut probe) = blocked().await;
        let (gate, reached, release) = test_terminal::Gate::new();
        *r.shared.encoded_gate.lock().unwrap() = Some(gate);
        r.clipboard("x".to_owned());
        r.close(CloseWait::Unbounded, Some(&detached()));
        probe.release();
        reached.await.unwrap();
        r.close(CloseWait::Bounded, None);
        drop(release);
        r.ended().await;
        let out = probe.output();
        assert!(out.ends_with(TEARDOWN_END), "{out:?}");
        assert!(!out.contains("\x1b]52"), "{out:?}");
    }

    #[tokio::test]
    async fn a_close_bounded_by_the_grace_drops_a_pending_clipboard() {
        let mut probe = dropped_while_blocked(|r| r.clipboard("x".to_owned())).await;
        probe.release();
        probe.released_writer().await;
        let out = probe.output();
        assert!(out.ends_with("\x1b[?1049l\x1b[?25h"), "{out:?}");
        assert!(!out.contains("\x1b]52"), "{out:?}");
    }
}
