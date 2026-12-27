//! The status bar's state: each attached session's expanded status line,
//! and what its formats read that the sessions do not hold.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use flummux_protocol::Style;

use super::{Effect, State};
use crate::command::PaneRow;
use crate::format::{
    Budget, Context, Fields, Format, LocalTime, Span, UserValues, Value, Variable,
};
use crate::job::JobStart;
use crate::model::{SessionId, WindowId};
use crate::render::{Bar, StatusLine};
use crate::settings::{MAX_STATUS_COMMANDS, StatusOptions};

/// The steps the expansions of one status line share: both sides, every
/// window's entry and the separator.
pub(crate) const STATUS_STEPS: usize = 65_536;

/// The bytes the parts of one status line write together: four times one
/// expansion's bound, as [`STATUS_STEPS`] is four times one expansion's
/// steps.
pub(crate) const STATUS_BYTES: usize = 262_144;

/// A session's expanded status line and the window each of its entries names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SessionLine {
    /// The line.
    pub(crate) line: StatusLine,
    /// The window of each of `line.windows`, by index.
    pub(crate) windows: Vec<WindowId>,
}

/// What the status bar keeps between renders.
#[derive(Debug, Default)]
pub(super) struct StatusState {
    /// The latest line of each session with an attached client.
    pub(super) lines: HashMap<SessionId, SessionLine>,
    /// Whether something that any line may show has changed since the
    /// lines were expanded, beyond what marks a session dirty or printed.
    pub(super) stale: bool,
    /// The latest reading of the local time.
    pub(super) time: Option<LocalTime>,
    /// The reading of the clock that [`StatusState::time`] came from.
    time_read: Option<WorkId>,
    /// The last line of each `#(command)`'s latest run, by command.
    pub(super) outputs: HashMap<String, String>,
    /// When the bar next ticks.
    pub(super) timer: Timer,
    /// The runs of `#(command)`s started and not yet reported, those a
    /// reload dropped included.
    pub(super) running: HashMap<WorkId, Run>,
    /// The identity of the next status work queued.
    next_work: u64,
    /// The `#(command)`s owed a run, in the order the formats name them:
    /// each tick marks every configured command that has no shown run going
    /// on, and [`State::start_status_commands`] starts them.
    pub(super) owed: Vec<String>,
}

impl StatusState {
    /// Forgets the outputs of every command not in `commands`. Their runs
    /// still going stay counted until they end, and their lines are ignored
    /// even if a later reload names the command again.
    pub(super) fn keep_only(&mut self, commands: &[String]) {
        self.outputs.retain(|command, _| commands.contains(command));
        for run in self.running.values_mut() {
            run.shows &= commands.contains(&run.command);
        }
    }

    /// Whether a run of `command` goes on; `showing`: only one whose line
    /// will be shown.
    fn runs(&self, command: &str, showing: bool) -> bool {
        self.running
            .values()
            .any(|run| run.command == command && (run.shows || !showing))
    }

    /// A new identity for status work, later than every one before it.
    fn next_work(&mut self) -> WorkId {
        let work = WorkId(self.next_work);
        self.next_work += 1;
        work
    }
}

/// The identity of one piece of [`StatusWork`], which its report carries
/// back, so it is told apart from later work of the same kind: a run from a
/// later run of the same command, a reading of the clock from a later one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct WorkId(u64);

/// A run of a `#(command)` that has not reported yet.
#[derive(Debug)]
pub(super) struct Run {
    /// The command, as the formats name it.
    pub(super) command: String,
    /// Whether its line is shown when it reports: false once a reload has
    /// dropped its command.
    pub(super) shows: bool,
}

/// Work the status bar has done off the state task.
#[derive(Debug)]
pub(crate) enum StatusWork {
    /// Read the local time, then report it with [`StatusReport::Clock`],
    /// naming the reading.
    ReadClock(WorkId),
    /// Run a `#(command)`, then report its last line with
    /// [`StatusReport::Job`], naming the run.
    Run(WorkId, JobStart),
}

/// What comes back of [`StatusWork`].
#[derive(Debug)]
pub(crate) enum StatusReport {
    /// A reading of the local time.
    Clock {
        /// The reading.
        read: WorkId,
        /// The local time it read.
        time: LocalTime,
    },
    /// A `#(command)`'s run ended.
    Job {
        /// The run.
        run: WorkId,
        /// The last line it printed, if any.
        output: Option<String>,
    },
}

/// When the status bar's next tick is due.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Timer {
    /// As soon as a client is attached: nothing has ticked since the server
    /// started or the configuration was last applied.
    #[default]
    Unarmed,
    /// At this moment.
    At(Instant),
    /// Not until the configuration is applied again: `status-interval` is 0
    /// and the one tick has happened.
    Idle,
}

/// A pane's row as the status formats see it: its variables, and the
/// readings the status bar holds.
struct StatusRow<'a> {
    /// The pane.
    row: &'a PaneRow,
    /// The latest reading of the local time.
    time: Option<&'a LocalTime>,
    /// The `#(command)` outputs.
    outputs: &'a HashMap<String, String>,
}

impl Fields for StatusRow<'_> {
    fn value(&self, var: Variable) -> Option<Value<'_>> {
        self.row.value(var)
    }

    fn local_time(&self) -> Option<&LocalTime> {
        self.time
    }

    fn job_output(&self, command: &str) -> Option<&str> {
        self.outputs.get(command).map(String::as_str)
    }
}

impl State {
    /// `session`'s status line, expanded now: `None` when the bar is off or
    /// the session is gone. The expansions share [`STATUS_STEPS`] and
    /// [`STATUS_BYTES`], and a part that fails shows the error's text
    /// instead.
    pub(crate) fn status_line(&self, session: SessionId) -> Option<SessionLine> {
        let options = &self.config.status;
        options.position?;
        let rows = self.status_rows(session, options.fields);
        let fields: Vec<StatusRow<'_>> = rows
            .iter()
            .map(|row| StatusRow {
                row,
                time: self.status.time.as_ref(),
                outputs: &self.status.outputs,
            })
            .collect();
        let current = rows.iter().position(|row| row.window.active)?;
        let user = self.user_values(session);
        let mut budget = Budget::new(STATUS_STEPS).with_bytes(STATUS_BYTES);
        let mut part = |format: &Format, row: &StatusRow<'_>| {
            expand_part(format, row, user, &mut budget, options.style)
        };
        let left = part(&options.left, &fields[current]);
        let windows = fields
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let format = if index == current {
                    &options.current
                } else {
                    &options.window
                };
                part(format, row)
            })
            .collect();
        let separator = part(&options.separator, &fields[current]);
        let right = part(&options.right, &fields[current]);
        Some(SessionLine {
            line: StatusLine {
                left,
                right,
                windows,
                current: Some(current),
                separator,
            },
            windows: rows.iter().map(|row| row.window.id).collect(),
        })
    }

    /// [`State::status_due`] now by the state's clock.
    #[cfg(test)]
    pub(crate) fn status_deadline(&self) -> Option<Instant> {
        self.status_due(self.now())
    }

    /// When the status bar next ticks, as it is at `now`: `None` while the
    /// bar is off, no client is attached or the timer is idle, and `now`
    /// while the timer is unarmed.
    pub(super) fn status_due(&self, now: Instant) -> Option<Instant> {
        if !self.status_shown() {
            return None;
        }
        match self.status.timer {
            Timer::Unarmed => Some(now),
            Timer::At(at) => Some(at),
            Timer::Idle => None,
        }
    }

    /// Ticks the status bar if its tick is due: reads the local time, owes a
    /// run to each `#(command)` with no shown run going on and starts those
    /// that may start, and sets the next tick `status-interval` from now, or
    /// none when the interval is 0.
    pub(crate) fn status_tick(&mut self) {
        let now = self.now();
        if self.status_due(now).is_none_or(|due| due > now) {
            return;
        }
        self.status.timer = match self.config.status.interval {
            Some(interval) => Timer::At(now + interval),
            None => Timer::Idle,
        };
        let read = self.status.next_work();
        self.effects
            .push(Effect::Status(StatusWork::ReadClock(read)));
        self.status.owed = self
            .config
            .status
            .commands
            .iter()
            .filter(|command| !self.status.runs(command, true))
            .cloned()
            .collect();
        self.start_status_commands();
    }

    /// Whether the bar is on and a client is attached, so that the bar is
    /// on some screen and its `#(command)`s may run.
    fn status_shown(&self) -> bool {
        self.config.status.position.is_some()
            && self
                .clients
                .values()
                .any(|client| client.attached.is_some())
    }

    /// Starts, in order, each `#(command)` owed a run that may start now.
    /// One may start only while the bar is on, a client is attached, the
    /// command is still configured, fewer than [`MAX_STATUS_COMMANDS`] runs
    /// go on and no run of it goes on (one a reload dropped included); one
    /// that may not stays owed. This is the only place a status command
    /// starts, and it is called on every event that can make that condition
    /// hold: a tick, a run ending, a client attaching and a reload.
    pub(super) fn start_status_commands(&mut self) {
        if !self.status_shown() {
            return;
        }
        let owed = std::mem::take(&mut self.status.owed);
        for command in owed {
            if !self.config.status.commands.contains(&command) {
                continue;
            }
            let full = self.status.running.len() >= MAX_STATUS_COMMANDS;
            if full || self.status.runs(&command, false) {
                self.status.owed.push(command);
                continue;
            }
            let run = self.status.next_work();
            let start = JobStart {
                command: command.clone(),
                env: self.pane_env.clone(),
            };
            let shows = true;
            self.status.running.insert(run, Run { command, shows });
            self.effects
                .push(Effect::Status(StatusWork::Run(run, start)));
        }
    }

    /// Takes in what status work reports. A reading of the clock, and a
    /// run's line if it printed one, are shown from the next render; a
    /// reading queued before the one shown, and the line of a run whose
    /// command a reload dropped, are ignored. A run that ends frees its
    /// place for a command owed a run.
    pub(crate) fn status_report(&mut self, report: StatusReport) {
        match report {
            StatusReport::Clock { read, time } => {
                if self.status.time_read.is_some_and(|shown| shown > read) {
                    return;
                }
                self.status.time = Some(time);
                self.status.time_read = Some(read);
                self.status.stale = true;
            }
            StatusReport::Job { run, output } => {
                let Some(ended) = self.status.running.remove(&run) else {
                    return;
                };
                self.start_status_commands();
                if let Some(output) = output.filter(|_| ended.shows) {
                    self.status.outputs.insert(ended.command, output);
                    self.status.stale = true;
                }
            }
        }
    }

    /// Expands again the line of each session with an attached client whose
    /// line may have changed (the lines are stale, the session is dirty, a
    /// pane of it on show printed, or a client of it needs a full redraw), and
    /// marks dirty each session whose line did change. Forgets the lines of
    /// sessions no client is attached to.
    pub(crate) fn refresh_status(&mut self) {
        let attached: HashSet<SessionId> = self.viewed_sessions().collect();
        self.status.lines.retain(|id, _| attached.contains(id));
        let stale = std::mem::take(&mut self.status.stale);
        for session in attached {
            let dirty = self
                .sessions
                .get(&session)
                .is_some_and(|s| s.dirty || s.printed);
            let full = self
                .clients
                .values()
                .any(|client| client.attached == Some(session) && client.needs_full);
            if !(stale || dirty || full) {
                continue;
            }
            let Some(line) = self.status_line(session) else {
                self.status.lines.remove(&session);
                continue;
            };
            if self.status.lines.get(&session) != Some(&line) {
                self.status.lines.insert(session, line);
                if let Some(session) = self.sessions.get_mut(&session) {
                    session.dirty = true;
                }
            }
        }
    }
}

/// The line of a session that has none yet.
static NO_LINE: SessionLine = SessionLine {
    line: StatusLine {
        left: Vec::new(),
        right: Vec::new(),
        windows: Vec::new(),
        current: None,
        separator: Vec::new(),
    },
    windows: Vec::new(),
};

/// `session`'s bar, as `options` lay it out, and the window of each of its
/// entries: `None` when the bar is off, and an empty bar when the session has
/// no line.
pub(super) fn bar_of<'a>(
    status: &'a StatusState,
    options: &'a StatusOptions,
    session: SessionId,
) -> Option<(Bar<'a>, &'a [WindowId])> {
    let session_line = status.lines.get(&session).unwrap_or(&NO_LINE);
    let bar = Bar {
        line: &session_line.line,
        style: options.style,
        left_length: options.left_length,
        right_length: options.right_length,
        position: options.position?,
    };
    Some((bar, &session_line.windows))
}

/// One part of a status line: `format` expanded for `row` from `style`,
/// with its steps taken out of `budget`, or the error's text in `style`.
fn expand_part(
    format: &Format,
    row: &dyn Fields,
    user: UserValues<'_>,
    budget: &mut Budget,
    style: Style,
) -> Vec<Span> {
    let ctx = Context { row, user };
    format
        .expand_styled_within(&ctx, style, budget)
        .unwrap_or_else(|error| {
            vec![Span {
                style,
                text: error.to_string(),
            }]
        })
}

#[cfg(test)]
mod tests;
