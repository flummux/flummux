//! What agents did, kept in memory within fixed bounds: each command and how
//! it went, one that needs a confirmation as one entry that is replaced when
//! the confirmation is over, how a question ended, the command lines agents
//! were refused, and agents coming and going. A report of an agent's state
//! that was simply allowed is left out. An entry holds ids, kinds, the
//! agent's label and the server's own words, never what an agent sent: a
//! failure is kept without its error, since errors quote.

use std::collections::{BTreeMap, VecDeque};

use super::State;
use crate::command::{Command, CommandKind, CommandTarget};
use crate::model::{AgentId, PaneId};
use crate::policy::{CommandLineRefused, Denied};

mod listing;
#[cfg(test)]
mod tests;

/// The most entries one agent has. What cannot be told to be any one agent's
/// shares one such bound.
const MAX_AGENT_ENTRIES: usize = 200;
/// The most entries all agents have together.
const MAX_ENTRIES: usize = 2_000;

/// What an agent did, or was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AgentEvent {
    /// It connected.
    Connected,
    /// Its connection closed.
    Left,
    /// It asked to run a command.
    Command {
        /// The kind of the command.
        kind: CommandKind,
        /// What the command acts on, if it acts on one object.
        target: Option<CommandTarget>,
        /// How it went.
        result: EntryResult,
    },
    /// A question it asked was over.
    QuestionEnded {
        /// How, in the server's own words, never the answer.
        how: String,
    },
    /// A process of its, or one that may be an agent's, was refused the
    /// command line.
    CommandLineRefused {
        /// The full name of the command, if the word it sent names one.
        command: Option<&'static str>,
        /// Why it was refused.
        reason: CommandLineRefused,
    },
}

/// How an agent's command went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EntryResult {
    /// It ran, and the policy asked nobody.
    Allowed,
    /// The person allowed it, and it ran.
    Confirmed,
    /// It was refused, for this reason.
    Denied(Denied),
    /// It could not be carried out.
    Failed,
    /// The person is asked by the prompt of this number, or waits to be.
    Waiting {
        /// The number of the prompt.
        prompt: u64,
    },
    /// The person refused it.
    Refused,
    /// Its confirmation went away unanswered, in the server's own words.
    Ended(String),
}

impl AgentEvent {
    /// That an agent asked to run `cmd`, which went as `result`.
    pub(crate) fn of(cmd: &Command, result: EntryResult) -> AgentEvent {
        AgentEvent::Command {
            kind: cmd.kind(),
            target: cmd.target(),
            result,
        }
    }
}

/// Who an entry is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Doer {
    /// The agent; `None` when it cannot be told which.
    pub(crate) agent: Option<AgentId>,
    /// The label it chose itself, made safe to show; empty when not known.
    pub(crate) label: String,
    /// The pane it was started in, if it was in one.
    pub(crate) origin: Option<PaneId>,
}

/// One thing an agent did, however many times in a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    /// When it last happened, in whole seconds since the Unix epoch.
    pub(crate) time: u64,
    /// Who did it.
    pub(crate) by: Doer,
    /// What happened.
    pub(crate) event: AgentEvent,
    /// How many times in a row the agent did it.
    pub(crate) times: u64,
    /// What [`AgentHistory::changes`] was once it was last recorded: higher
    /// than that of every entry before it, and a new one each time it is
    /// counted again.
    pub(crate) serial: u64,
}

/// What agents did, in the order it happened, within fixed bounds.
#[derive(Debug, Default)]
pub(crate) struct AgentHistory {
    /// The entries, oldest first.
    entries: VecDeque<Entry>,
    /// The agents connected now.
    connected: BTreeMap<AgentId, Doer>,
    /// How many entries have been dropped to keep the bounds.
    dropped: u64,
    /// How many times the entries have changed.
    changes: u64,
}

impl AgentHistory {
    /// Records that `agent`, labelled `label` and started in `origin`,
    /// connected at `time`.
    pub(crate) fn connect(
        &mut self,
        time: u64,
        agent: AgentId,
        label: String,
        origin: Option<PaneId>,
    ) {
        let doer = Doer {
            agent: Some(agent),
            label,
            origin,
        };
        self.connected.insert(agent, doer);
        self.record(time, Some(agent), AgentEvent::Connected);
    }

    /// Records that `agent` left at `time`. From now on its entries are the
    /// first to give way.
    pub(crate) fn leave(&mut self, time: u64, agent: AgentId) {
        self.record(time, Some(agent), AgentEvent::Left);
        self.connected.remove(&agent);
    }

    /// Records that `agent` did `event` at `time`: counted in its newest
    /// entry when that is the same event, and otherwise a new entry, for
    /// which an old one may give way.
    pub(crate) fn record(&mut self, time: u64, agent: Option<AgentId>, event: AgentEvent) {
        self.changes += 1;
        let newest = self.entries.iter().rposition(|e| e.by.agent == agent);
        let repeated = newest.filter(|&at| self.entries[at].event == event);
        if let Some(mut entry) = repeated.and_then(|at| self.entries.remove(at)) {
            entry.time = time;
            entry.times += 1;
            entry.serial = self.changes;
            self.entries.push_back(entry);
            return;
        }
        let by = self.doer(agent, newest);
        self.make_room(agent);
        self.entries.push_back(Entry {
            time,
            by,
            event,
            times: 1,
            serial: self.changes,
        });
    }

    /// Takes out the entry that waits for `prompt`, if it is still there.
    pub(crate) fn settle(&mut self, prompt: u64) {
        let waits = |entry: &Entry| match entry.event {
            AgentEvent::Command {
                result: EntryResult::Waiting { prompt: asked },
                ..
            } => asked == prompt,
            _ => false,
        };
        if let Some(at) = self.entries.iter().rposition(waits) {
            self.entries.remove(at);
            self.changes += 1;
        }
    }

    /// Who `agent` is, whose newest entry is at `newest`: as it connected,
    /// or, once it has left, as that entry has it.
    fn doer(&self, agent: Option<AgentId>, newest: Option<usize>) -> Doer {
        agent
            .and_then(|agent| self.connected.get(&agent))
            .or_else(|| Some(&self.entries.get(newest?)?.by))
            .cloned()
            .unwrap_or(Doer {
                agent,
                label: String::new(),
                origin: None,
            })
    }

    /// Drops an entry if one more of `agent`'s would pass a bound: its own
    /// oldest when it has all it may, else the one [`Self::spare`] names.
    fn make_room(&mut self, agent: Option<AgentId>) {
        let own = |entry: &Entry| entry.by.agent == agent;
        let given_way = if self.entries.iter().filter(|e| own(e)).count() >= MAX_AGENT_ENTRIES {
            self.entries.iter().position(own)
        } else if self.entries.len() >= MAX_ENTRIES {
            self.spare()
        } else {
            None
        };
        if given_way.and_then(|at| self.entries.remove(at)).is_some() {
            self.dropped += 1;
        }
    }

    /// The entry that gives way when the history is full: the oldest of an
    /// agent that is not connected, else the oldest of the agent with the
    /// most.
    fn spare(&self) -> Option<usize> {
        let gone = |entry: &Entry| {
            let agent = entry.by.agent;
            agent.is_none_or(|agent| !self.connected.contains_key(&agent))
        };
        self.entries.iter().position(gone).or_else(|| {
            let mut held = BTreeMap::<_, usize>::new();
            for entry in &self.entries {
                *held.entry(entry.by.agent).or_default() += 1;
            }
            let most = held.values().max()?;
            self.entries
                .iter()
                .position(|entry| held.get(&entry.by.agent) == Some(most))
        })
    }

    /// The entries, oldest first.
    pub(crate) fn entries(&self) -> impl DoubleEndedIterator<Item = &Entry> {
        self.entries.iter()
    }

    /// How many entries have been dropped to keep the bounds.
    pub(crate) fn dropped(&self) -> u64 {
        self.dropped
    }

    /// How many times the entries have changed: each time something was
    /// recorded, and each time an entry was taken out.
    pub(crate) fn changes(&self) -> u64 {
        self.changes
    }

    /// The events of `agent`, oldest first, each with its count.
    #[cfg(test)]
    pub(crate) fn events_of(&self, agent: Option<AgentId>) -> Vec<(AgentEvent, u64)> {
        self.entries()
            .filter(|entry| entry.by.agent == agent)
            .map(|entry| (entry.event.clone(), entry.times))
            .collect()
    }
}

impl State {
    /// Adds what `agent` did, now, to the history; `None` when it cannot be
    /// told which agent.
    pub(super) fn note_agent(&mut self, agent: Option<AgentId>, event: AgentEvent) {
        let time = self.clock.unix_seconds();
        self.agent_history.record(time, agent, event);
    }
}
