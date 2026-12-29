//! What agents did, as text: a row for each entry of the history, and the
//! rows a listing asks for.

use super::{AgentEvent, AgentHistory, Doer, Entry, EntryResult};
use crate::command::{ActivityRow, CommandKind, CommandTarget, Outcome};
use crate::model::{AgentId, PaneId};
use crate::state::State;
use crate::state::describe::quoted;

impl State {
    /// What the history of agents holds, oldest first: of `agent` alone when
    /// there is one, and with `refused` only what was denied or refused.
    pub(in crate::state) fn list_agent_activity(
        &self,
        agent: Option<AgentId>,
        refused: bool,
    ) -> Outcome {
        let history = &self.agent_history;
        let rows = history
            .rows(refused, |entry| agent.is_none() || entry.by.agent == agent)
            .map(|(_, row)| row)
            .collect();
        Outcome::AgentActivityListed {
            rows,
            dropped: history.dropped(),
        }
    }
}

impl AgentHistory {
    /// What the agents started in `pane` did, newest first, and with `refused`
    /// only what was denied or refused: a row for each entry, after its serial
    /// number.
    pub(in crate::state) fn pane_activity(
        &self,
        pane: PaneId,
        refused: bool,
    ) -> Vec<(u64, ActivityRow)> {
        self.rows(refused, |entry| entry.by.origin == Some(pane))
            .rev()
            .collect()
    }

    /// A row for each entry that is `wanted`, after its serial number, oldest
    /// first, and with `refused` only for what was denied or refused.
    fn rows(
        &self,
        refused: bool,
        wanted: impl Fn(&Entry) -> bool,
    ) -> impl DoubleEndedIterator<Item = (u64, ActivityRow)> {
        self.entries()
            .filter(move |entry| wanted(entry) && (!refused || entry.event.is_refusal()))
            .map(|entry| {
                let row = ActivityRow {
                    time: entry.time,
                    text: entry_text(entry),
                };
                (entry.serial, row)
            })
    }
}

impl AgentEvent {
    /// Whether the policy or a person said no to the agent.
    fn is_refusal(&self) -> bool {
        matches!(
            self,
            AgentEvent::CommandLineRefused { .. }
                | AgentEvent::Command {
                    result: EntryResult::Denied(_) | EntryResult::Refused,
                    ..
                }
        )
    }
}

/// `WHO: WHAT` for `entry`, and how many times when it was more than once.
fn entry_text(entry: &Entry) -> String {
    let by = &entry.by;
    let what = match &entry.event {
        AgentEvent::Connected => match by.origin {
            Some(pane) => format!("connected in {pane}"),
            None => "connected".to_owned(),
        },
        AgentEvent::Left => "disconnected".to_owned(),
        AgentEvent::Command {
            kind,
            target,
            result,
        } => command_text(*kind, *target, result),
        AgentEvent::QuestionEnded { how } => format!("question ended: {how}"),
        AgentEvent::CommandLineRefused { command, reason } => {
            format!("{}: {reason}", command.unwrap_or("unknown command"))
        }
    };
    let who = doer_text(by);
    match entry.times {
        1 => format!("{who}: {what}"),
        times => format!("{who}: {what} (x{times})"),
    }
}

/// `by`'s number and its label in quotes, if it has one. The number is
/// flummux's own and comes first, since an agent chooses its label.
fn doer_text(by: &Doer) -> String {
    match by.agent {
        None => "unknown agent".to_owned(),
        Some(agent) if by.label.is_empty() => agent.to_string(),
        Some(agent) => format!("{agent} {}", quoted(&by.label)),
    }
}

/// `KIND TARGET: RESULT` for a command of `kind` on `target`.
fn command_text(kind: CommandKind, target: Option<CommandTarget>, result: &EntryResult) -> String {
    let result = match result {
        EntryResult::Allowed => "allowed".to_owned(),
        EntryResult::Confirmed => "confirmed".to_owned(),
        EntryResult::Denied(denied) if denied.kind == kind => format!("denied: {}", denied.reason),
        EntryResult::Denied(denied) => format!("denied for {}: {}", denied.kind, denied.reason),
        EntryResult::Failed => "failed".to_owned(),
        EntryResult::Waiting { .. } => "waiting for the user's answer".to_owned(),
        EntryResult::Refused => "refused by the user".to_owned(),
        EntryResult::Ended(how) => format!("not answered: {how}"),
    };
    match target {
        Some(target) => format!("{kind} {target}: {result}"),
        None => format!("{kind}: {result}"),
    }
}

#[cfg(test)]
mod tests {
    use flummux_config::InputMode;

    use super::*;
    use crate::clock::MANUAL_START;
    use crate::command::Command;
    use crate::policy::{CommandLineRefused, Denied, Policy};
    use crate::state::harness::{Harness, P0, agent, human};

    /// The text of what agent 3, labelled `label` and started in `origin`,
    /// did `times` times in a row.
    fn told_from(origin: Option<PaneId>, label: &str, event: AgentEvent, times: u64) -> String {
        let by = Doer {
            agent: Some(AgentId(3)),
            label: label.to_owned(),
            origin,
        };
        entry_text(&Entry {
            time: 0,
            by,
            event,
            times,
            serial: 1,
        })
    }

    /// The text of what agent 3, labelled `label` and started in no pane, did
    /// `times` times in a row.
    fn told(label: &str, event: AgentEvent, times: u64) -> String {
        told_from(None, label, event, times)
    }

    /// A split of `%4` that went as `result`.
    fn ran(result: EntryResult) -> AgentEvent {
        AgentEvent::Command {
            kind: CommandKind::SplitPane,
            target: Some(CommandTarget::Pane(PaneId(4))),
            result,
        }
    }

    #[test]
    fn each_entry_is_told_in_words() {
        let denied = |kind| EntryResult::Denied(Denied { kind, reason: "no" });
        let ended = "request cancelled".to_owned();
        let results = [
            (EntryResult::Allowed, "allowed"),
            (EntryResult::Confirmed, "confirmed"),
            (denied(CommandKind::SplitPane), "denied: no"),
            (denied(CommandKind::SelectPane), "denied for pane.focus: no"),
            (EntryResult::Failed, "failed"),
            (
                EntryResult::Waiting { prompt: 7 },
                "waiting for the user's answer",
            ),
            (EntryResult::Refused, "refused by the user"),
            (EntryResult::Ended(ended), "not answered: request cancelled"),
        ];
        for (result, words) in results {
            let expected = format!("agent 3 \"claude\": pane.split %4: {words}");
            assert_eq!(told("claude", ran(result), 1), expected);
        }
    }

    #[test]
    fn every_other_event_is_told_in_words() {
        let reason = CommandLineRefused::Agent(AgentId(3));
        let refused = |command| AgentEvent::CommandLineRefused { command, reason };
        let listing = AgentEvent::Command {
            kind: CommandKind::NewSession,
            target: None,
            result: EntryResult::Allowed,
        };
        let chosen = AgentEvent::QuestionEnded {
            how: "chosen".to_owned(),
        };
        let events = [
            (None, AgentEvent::Connected, 1, "connected".to_owned()),
            (
                Some(P0),
                AgentEvent::Connected,
                1,
                "connected in %0".to_owned(),
            ),
            (Some(P0), AgentEvent::Left, 1, "disconnected".to_owned()),
            (None, chosen, 1, "question ended: chosen".to_owned()),
            (None, listing, 6, "session.new: allowed (x6)".to_owned()),
            (
                None,
                refused(Some("kill-pane")),
                1,
                format!("kill-pane: {reason}"),
            ),
            (None, refused(None), 1, format!("unknown command: {reason}")),
        ];
        for (origin, event, times, words) in events {
            let expected = format!("agent 3 \"claude\": {words}");
            assert_eq!(told_from(origin, "claude", event, times), expected);
        }
    }

    #[test]
    fn a_label_cannot_imitate_the_rest_of_a_line() {
        let forged = told(r#"x": pane.kill %0: allowed"#, AgentEvent::Left, 1);
        assert_eq!(
            forged,
            r#"agent 3 "x\": pane.kill %0: allowed": disconnected"#
        );
        assert_eq!(told("", AgentEvent::Left, 1), "agent 3: disconnected");
    }

    /// The rows of `outcome`, which is a listing of what agents did.
    fn rows_of(outcome: Outcome) -> Vec<ActivityRow> {
        match outcome {
            Outcome::AgentActivityListed { rows, .. } => rows,
            other => panic!("not a listing: {other:?}"),
        }
    }

    #[test]
    fn the_flags_choose_the_entries() {
        let mut h = Harness::safe();
        let history = &mut h.state.agent_history;
        for n in 0..2 {
            history.connect(n, AgentId(n), format!("a{n}"), None);
            history.record(n + 2, Some(AgentId(n)), ran(EntryResult::Allowed));
        }
        let denied = Denied {
            kind: CommandKind::SplitPane,
            reason: "no",
        };
        let how = "chosen".to_owned();
        let ended = EntryResult::Ended("connection gone".to_owned());
        let refused = AgentEvent::CommandLineRefused {
            command: None,
            reason: CommandLineRefused::Agent(AgentId(1)),
        };
        let rest = [
            (0, ran(EntryResult::Denied(denied))),
            (1, ran(EntryResult::Refused)),
            (0, ran(EntryResult::Failed)),
            (1, ran(ended)),
            (0, AgentEvent::QuestionEnded { how }),
            (1, refused),
        ];
        for (time, (n, event)) in (4..).zip(rest) {
            history.record(time, Some(AgentId(n)), event);
        }
        let times = |agent: Option<u64>, refused| {
            let listed = h.state.list_agent_activity(agent.map(AgentId), refused);
            let rows = rows_of(listed);
            rows.iter().map(|row| row.time).collect::<Vec<_>>()
        };
        assert_eq!(times(None, false), [0, 2, 1, 3, 4, 5, 6, 7, 8, 9]);
        assert_eq!(times(None, true), [4, 5, 9]);
        assert_eq!(times(Some(1), false), [1, 3, 5, 7, 9]);
        assert_eq!(times(Some(1), true), [5, 9]);
        assert_eq!(times(Some(9), false), []);
        let rows = rows_of(h.state.list_agent_activity(Some(AgentId(1)), true));
        assert_eq!(
            rows[0].text,
            "agent 1 \"a1\": pane.split %4: refused by the user"
        );
    }

    #[test]
    fn a_refusal_of_no_known_agent_is_listed() {
        let mut h = Harness::safe();
        let event = AgentEvent::CommandLineRefused {
            command: Some("kill-pane"),
            reason: CommandLineRefused::Unknown,
        };
        h.state.note_agent(None, event);
        let row = ActivityRow {
            time: MANUAL_START,
            text: "unknown agent: kill-pane: command line refused: cannot tell whether an agent's process sent this ([agents] command-line = \"deny\")".to_owned(),
        };
        let list = |agent, refused| rows_of(h.state.list_agent_activity(agent, refused));
        assert_eq!(list(None, false), std::slice::from_ref(&row));
        assert_eq!(list(None, true), [row]);
        assert_eq!(list(Some(AgentId(0)), false), []);
    }

    #[test]
    fn only_a_person_may_list_what_agents_did_by_default() {
        let mut h = Harness::safe();
        let list = || Command::ListAgentActivity {
            agent: None,
            refused: false,
        };
        let denied = h.run(agent(1), list()).unwrap_err().to_string();
        assert_eq!(
            denied,
            "agent.activity denied: agents may not read what agents did unless allowed in [agents] allow"
        );
        h.state.config.policy =
            Policy::with_dangerous([CommandKind::AgentActivity], InputMode::OwnPanes);
        assert!(matches!(
            h.run(agent(1), list()),
            Ok(Outcome::AgentActivityListed { .. })
        ));
        let first = h.run(human(1), list()).unwrap();
        assert_eq!(h.run(human(1), list()).unwrap(), first);
        assert_eq!(rows_of(first).len(), 2, "only what the agent asked");
    }
}
