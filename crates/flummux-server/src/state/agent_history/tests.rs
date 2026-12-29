use flummux_protocol::ReportedState;

use super::AgentEvent::{Connected, Left};
use super::*;
use crate::clock::MANUAL_START;
use crate::command::{Actor, Axis, Command, CommandError, Outcome};
use crate::model::ClientId;
use crate::outbox::OutboxReceiver;
use crate::pty::INPUT_BACKLOG;
use crate::state::harness::{Harness, P0, agent, human, split};

/// What an agent did to `%pane`, and how it went.
fn ran(kind: CommandKind, pane: u32, result: EntryResult) -> AgentEvent {
    AgentEvent::Command {
        kind,
        target: Some(CommandTarget::Pane(PaneId(pane))),
        result,
    }
}

/// An allowed read of `%pane`.
fn read(pane: u32) -> AgentEvent {
    ran(CommandKind::CapturePane, pane, EntryResult::Allowed)
}

/// Agents 0 to `agents - 1`, connected at time 0, labelled with their
/// numbers and in no pane.
fn connected(agents: u64) -> AgentHistory {
    let mut h = AgentHistory::default();
    for n in 0..agents {
        h.connect(0, AgentId(n), format!("agent {n}"), None);
    }
    h
}

impl AgentHistory {
    /// Records that agent `n` did `event` at `time`.
    fn did(&mut self, time: u64, n: u64, event: AgentEvent) {
        self.record(time, Some(AgentId(n)), event);
    }

    /// The events of agent `n`, each with its count.
    fn of(&self, n: u64) -> Vec<(AgentEvent, u64)> {
        self.events_of(Some(AgentId(n)))
    }

    /// The newest entry.
    fn newest(&self) -> &Entry {
        self.entries().next_back().unwrap()
    }
}

#[test]
fn an_event_repeated_in_a_row_is_one_entry_with_a_count() {
    let mut h = connected(2);
    for (time, agent) in [(1, 0), (2, 1), (3, 0)] {
        h.did(time, agent, read(1));
    }
    assert_eq!(h.of(0), [(Connected, 1), (read(1), 2)]);
    let last = h.newest();
    assert_eq!(
        (last.time, last.by.agent),
        (3, Some(AgentId(0))),
        "the latest time, at the end"
    );
    h.did(4, 0, read(2));
    h.did(5, 0, read(1));
    let kept = [(Connected, 1), (read(1), 2), (read(2), 1), (read(1), 1)];
    assert_eq!(h.of(0), kept);
    assert_eq!(h.dropped(), 0, "folding drops nothing");
}

#[test]
fn another_kind_target_or_result_is_another_entry() {
    let mut h = connected(1);
    let kill = |result| ran(CommandKind::KillPane, 2, result);
    let denied = EntryResult::Denied(Denied {
        kind: CommandKind::KillPane,
        reason: "no",
    });
    let events = [
        read(1),
        read(2),
        kill(EntryResult::Allowed),
        kill(EntryResult::Failed),
        kill(denied),
    ];
    for event in events.clone() {
        h.did(1, 0, event);
    }
    let mut expected = vec![(Connected, 1)];
    expected.extend(events.map(|event| (event, 1)));
    assert_eq!(h.of(0), expected);
}

#[test]
fn a_busy_agent_loses_its_own_oldest() {
    let mut h = connected(2);
    for n in 0..500 {
        h.did(1, 0, read(n));
    }
    let kept = h.of(0);
    assert_eq!((kept.len(), &kept[0]), (200, &(read(300), 1)));
    assert_eq!(h.of(1), [(Connected, 1)], "the quiet one keeps its own");
    assert_eq!(h.dropped(), 301);
}

/// Twelve connected agents, of whom the first ten have filled the history.
fn full() -> AgentHistory {
    let mut h = connected(12);
    for agent in 0..10 {
        for n in 0..199 {
            h.did(1, agent, read(n));
        }
    }
    h
}

#[test]
fn with_everyone_connected_the_agent_with_the_most_gives_way() {
    let h = full();
    assert_eq!(h.entries().count(), 2000);
    assert_eq!(h.dropped(), 2);
    for quiet in [10, 11] {
        assert_eq!(h.of(quiet), [(Connected, 1)]);
    }
    for busy in 0..10 {
        assert!(h.of(busy).len() >= 199);
    }
}

#[test]
fn an_agent_that_left_gives_way_first() {
    let mut h = full();
    h.leave(2, AgentId(9));
    let counts = |h: &AgentHistory| (0..12).map(|n| h.of(n).len()).collect::<Vec<_>>();
    let mut expected = counts(&h);
    for n in 0..5 {
        h.did(3, 10, read(n));
    }
    expected[9] -= 5;
    expected[10] += 5;
    assert_eq!(counts(&h), expected);
}

#[test]
fn short_connections_leave_a_connected_agents_entries() {
    let mut h = connected(1);
    h.did(1, 0, read(1));
    for n in 1..=3000 {
        h.connect(2, AgentId(n), String::new(), None);
        h.leave(2, AgentId(n));
    }
    assert_eq!(h.entries().count(), 2000);
    assert_eq!(h.dropped(), 4002);
    assert_eq!(h.of(0), [(Connected, 1), (read(1), 1)]);
    assert_eq!(h.connected.len(), 1);
}

#[test]
fn entries_stand_in_the_order_they_happened() {
    let mut h = connected(1);
    h.did(10, 0, read(1));
    h.did(5, 0, read(2));
    let times: Vec<u64> = h.entries().map(|entry| entry.time).collect();
    assert_eq!(times, [0, 10, 5]);
}

#[test]
fn an_agent_that_left_keeps_its_label_and_origin() {
    let mut h = AgentHistory::default();
    h.connect(1, AgentId(3), "cc".to_owned(), Some(P0));
    h.leave(2, AgentId(3));
    h.did(3, 3, read(1));
    let known = Doer {
        agent: Some(AgentId(3)),
        label: "cc".to_owned(),
        origin: Some(P0),
    };
    assert_eq!(h.newest().by, known);
    for agent in [None, Some(AgentId(9))] {
        h.record(4, agent, read(1));
        let unknown = Doer {
            agent,
            label: String::new(),
            origin: None,
        };
        assert_eq!(h.newest().by, unknown);
    }
}

#[test]
fn an_agents_last_entry_gives_way_to_its_next_and_passes_on_its_label() {
    let mut h = connected(10);
    h.connect(0, AgentId(20), "cc".to_owned(), Some(P0));
    h.leave(0, AgentId(20));
    for n in 0..1989 {
        h.did(1, u64::from(n / 199), read(n));
    }
    assert_eq!((h.of(20), h.dropped()), (vec![(Left, 1)], 1));
    h.did(2, 20, read(1));
    assert_eq!((h.of(20), h.dropped()), (vec![(read(1), 1)], 2));
    let by = &h.newest().by;
    assert_eq!((by.label.as_str(), by.origin), ("cc", Some(P0)));
}

/// Client 1 viewing `%0`, and client 2, which is agent 0, `cc`, in `%0`,
/// after it split `%0`.
fn an_agent_that_split() -> (Harness, [OutboxReceiver; 2]) {
    let (mut h, viewer) = Harness::viewing(INPUT_BACKLOG);
    let seat = h.client(2, 80, 24);
    h.state
        .register_agent(ClientId(2), Some(0), Some("cc".into()))
        .unwrap();
    h.agent_split(0, 0);
    (h, [viewer, seat])
}

#[test]
fn each_command_of_an_agent_is_an_entry_with_its_result() {
    let (mut h, _rxs) = an_agent_that_split();
    let denied = h.run(agent(0), Command::KillPane { pane: P0 });
    assert!(matches!(denied, Err(CommandError::Denied(_))));
    for _ in 0..2 {
        let failed = h.run(agent(0), split(99, Axis::LeftRight, false));
        assert!(matches!(failed, Err(CommandError::PaneNotFound(_))));
    }
    h.run(human(1), split(0, Axis::LeftRight, false)).unwrap();

    let refusal = EntryResult::Denied(Denied {
        kind: CommandKind::KillPane,
        reason: "agents may not close a pane they did not create unless allowed in [agents] allow",
    });
    let expected = [
        (Connected, 1),
        (ran(CommandKind::SplitPane, 0, EntryResult::Allowed), 1),
        (ran(CommandKind::KillPane, 0, refusal), 1),
        (ran(CommandKind::SplitPane, 99, EntryResult::Failed), 2),
    ];
    let history = &h.state.agent_history;
    assert_eq!(history.of(0), expected);
    assert_eq!(history.entries().count(), 4, "nothing of the person's");
    for entry in history.entries() {
        assert_eq!(entry.time, MANUAL_START);
        assert_eq!((entry.by.label.as_str(), entry.by.origin), ("cc", Some(P0)));
    }
}

#[test]
fn a_report_is_an_entry_only_when_refused_failed_or_confirmed() {
    let report = || Command::ReportState {
        state: ReportedState::Working,
    };
    let entry = |result| AgentEvent::of(&report(), result);

    let (mut h, _rxs) = an_agent_that_split();
    h.report(2, ReportedState::Working);
    h.agent_split(0, 0);
    let split = ran(CommandKind::SplitPane, 0, EntryResult::Allowed);
    let expected = [(Connected, 1), (split, 2)];
    assert_eq!(h.state.agent_history.of(0), expected);

    let paneless = Actor::Agent {
        id: AgentId(7),
        origin_pane: None,
    };
    assert!(h.run(paneless, report()).is_err());
    let failed = [(entry(EntryResult::Failed), 1)];
    assert_eq!(h.state.agent_history.of(7), failed);

    let audit = |by| h.state.audit(&agent(0), &report(), by).unwrap();
    let denied = Denied {
        kind: CommandKind::ReportState,
        reason: "no",
    };
    assert_eq!(
        audit(None).event(&Err(CommandError::Denied(denied))),
        Some(entry(EntryResult::Denied(denied)))
    );
    assert_eq!(
        audit(Some(ClientId(1))).event(&Ok(Outcome::StateReported)),
        Some(entry(EntryResult::Confirmed))
    );
}

#[test]
fn an_agent_that_leaves_keeps_its_entries() {
    let (mut h, _rxs) = an_agent_that_split();
    h.state.remove_client(ClientId(2));
    let expected = [
        (Connected, 1),
        (ran(CommandKind::SplitPane, 0, EntryResult::Allowed), 1),
        (Left, 1),
    ];
    assert_eq!(h.state.agent_history.of(0), expected);
}

#[test]
fn serials_rise_through_the_history_and_a_repeat_gets_a_new_one() {
    let mut h = connected(2);
    h.did(1, 0, read(1));
    let (first, changes) = (h.newest().serial, h.changes());
    h.did(2, 1, read(1));
    h.did(3, 0, read(1));
    assert!(h.newest().serial > first && h.changes() == changes + 2);
    let serials: Vec<u64> = h.entries().map(|entry| entry.serial).collect();
    let rising = serials.windows(2).all(|pair| pair[0] < pair[1]);
    assert!(serials[0] > 0 && rising, "{serials:?}");
}
