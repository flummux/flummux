//! The status bar's state: each attached session's expanded status line,
//! and what its formats read that the sessions do not hold.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use super::{Effect, State};
use crate::command::PaneRow;
use crate::format::{
    Budget, Context, Fields, Format, LocalTime, Span, UserOptions, Value, Variable,
};
use crate::job::JobStart;
use crate::model::SessionId;
use crate::render::{Bar, BorderStyle, StatusLine};
use crate::settings::{MAX_STATUS_COMMANDS, StatusOptions};

/// The steps the expansions of one status line share: both sides, every
/// window's entry and the separator.
pub(crate) const STATUS_STEPS: usize = 65_536;

/// What the status bar keeps between renders.
#[derive(Debug, Default)]
pub(super) struct StatusState {
    /// The latest line of each session with an attached client.
    pub(super) lines: HashMap<SessionId, StatusLine>,
    /// Whether something that any line may show has changed since the
    /// lines were expanded, beyond what marks a session dirty.
    pub(super) stale: bool,
    /// The latest reading of the local time.
    pub(super) time: Option<LocalTime>,
    /// The last line of each `#(command)`'s latest run, by command.
    pub(super) outputs: HashMap<String, String>,
    /// When the bar next ticks.
    pub(super) timer: Timer,
    /// The `#(command)`s with a run started and not yet reported, those a
    /// reload dropped included.
    pub(super) running: HashSet<String>,
    /// The `#(command)`s the latest tick could not start because
    /// [`MAX_STATUS_COMMANDS`] runs went on, in the order the formats name
    /// them. Each starts once a run ends and frees a place.
    pub(super) deferred: Vec<String>,
}

impl StatusState {
    /// Forgets the outputs, and the deferred starts, of every command not in
    /// `commands`. Their runs still going stay counted until they end.
    pub(super) fn keep_only(&mut self, commands: &[String]) {
        self.outputs.retain(|command, _| commands.contains(command));
        self.deferred.retain(|command| commands.contains(command));
    }
}

/// Work the status bar has done off the state task.
#[derive(Debug)]
pub(crate) enum StatusWork {
    /// Read the local time, then report it with [`StatusReport::Clock`].
    ReadClock,
    /// Run a `#(command)`, then report its last line with
    /// [`StatusReport::Job`].
    Run(JobStart),
}

/// What comes back of [`StatusWork`].
#[derive(Debug)]
pub(crate) enum StatusReport {
    /// A reading of the local time.
    Clock(LocalTime),
    /// A `#(command)`'s run ended.
    Job {
        /// The command, as the formats name it.
        command: String,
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
    /// the session is gone. The expansions share [`STATUS_STEPS`], and a
    /// part that fails shows the error's text instead.
    pub(crate) fn status_line(&self, session: SessionId) -> Option<StatusLine> {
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
        let user = &self.config.user_options;
        let mut budget = Budget::new(STATUS_STEPS);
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
        Some(StatusLine {
            left,
            right,
            windows,
            current: Some(current),
            separator,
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

    /// Ticks the status bar if its tick is due: reads the local time,
    /// starts a run of each `#(command)` that is not running while fewer
    /// than [`MAX_STATUS_COMMANDS`] runs go on, defers the rest until runs
    /// end, and sets the next tick `status-interval` from now, or none when
    /// the interval is 0.
    pub(crate) fn status_tick(&mut self) {
        let now = self.now();
        if self.status_due(now).is_none_or(|due| due > now) {
            return;
        }
        self.status.timer = match self.config.status.interval {
            Some(interval) => Timer::At(now + interval),
            None => Timer::Idle,
        };
        self.effects.push(Effect::Status(StatusWork::ReadClock));
        self.status.deferred = self
            .config
            .status
            .commands
            .iter()
            .filter(|command| !self.status.running.contains(*command))
            .cloned()
            .collect();
        self.start_deferred();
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

    /// Starts the deferred `#(command)`s, in order, while fewer than
    /// [`MAX_STATUS_COMMANDS`] runs go on, the bar is on and a client is
    /// attached; otherwise they wait for the next tick.
    fn start_deferred(&mut self) {
        if !self.status_shown() {
            return;
        }
        let free = MAX_STATUS_COMMANDS.saturating_sub(self.status.running.len());
        let count = free.min(self.status.deferred.len());
        for command in self.status.deferred.drain(..count) {
            if self.status.running.insert(command.clone()) {
                let start = JobStart {
                    command,
                    env: self.pane_env.clone(),
                };
                self.effects.push(Effect::Status(StatusWork::Run(start)));
            }
        }
    }

    /// Takes in what status work reports. A reading of the clock, and a
    /// run's line if it printed one, are shown from the next render; the
    /// line of a command no format names any more is ignored. A run that
    /// ends frees its place for a deferred command.
    pub(crate) fn status_report(&mut self, report: StatusReport) {
        match report {
            StatusReport::Clock(time) => {
                self.status.time = Some(time);
                self.status.stale = true;
            }
            StatusReport::Job { command, output } => {
                if !self.status.running.remove(&command) {
                    return;
                }
                self.start_deferred();
                if !self.config.status.commands.contains(&command) {
                    return;
                }
                if let Some(output) = output {
                    self.status.outputs.insert(command, output);
                    self.status.stale = true;
                }
            }
        }
    }

    /// Expands again the line of each session with an attached client whose
    /// line may have changed (the lines are stale, the session is dirty, or
    /// a client of it needs a full redraw), and marks dirty each session
    /// whose line did change. Forgets the lines of sessions no client is
    /// attached to.
    pub(crate) fn refresh_status(&mut self) {
        let attached: HashSet<SessionId> = self
            .clients
            .values()
            .filter_map(|client| client.attached)
            .collect();
        self.status.lines.retain(|id, _| attached.contains(id));
        let stale = std::mem::take(&mut self.status.stale);
        for session in attached {
            let dirty = self.sessions.get(&session).is_some_and(|s| s.dirty);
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
static NO_LINE: StatusLine = StatusLine {
    left: Vec::new(),
    right: Vec::new(),
    windows: Vec::new(),
    current: None,
    separator: Vec::new(),
};

/// `session`'s bar, as `options` lay it out: `None` when the bar is off,
/// and an empty bar when the session has no line.
pub(super) fn bar_of<'a>(
    status: &'a StatusState,
    options: &'a StatusOptions,
    session: SessionId,
) -> Option<Bar<'a>> {
    Some(Bar {
        line: status.lines.get(&session).unwrap_or(&NO_LINE),
        style: options.style,
        left_length: options.left_length,
        right_length: options.right_length,
        position: options.position?,
    })
}

/// One part of a status line: `format` expanded for `row` from `style`,
/// with its steps taken out of `budget`, or the error's text in `style`.
fn expand_part(
    format: &Format,
    row: &dyn Fields,
    user: &UserOptions,
    budget: &mut Budget,
    style: BorderStyle,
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
